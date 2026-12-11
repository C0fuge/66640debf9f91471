//! Bounded Telegram video admission, mirroring the native upload's mp4.py.
//! Read only metadata from the verified stage, skipping all media payloads.
mod avc;
mod round;
pub(super) use round::video_note_duration;

use std::{fs::File, os::unix::fs::FileExt};

#[derive(Clone, Copy)]
struct Atom {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

struct Reader<'a> {
    file: &'a File,
    remaining: usize,
}

impl Reader<'_> {
    fn read<const N: usize>(&self, offset: u64, end: u64) -> Option<[u8; N]> {
        if offset.checked_add(N as u64)? > end {
            return None;
        }
        let mut bytes = [0; N];
        self.file.read_exact_at(&mut bytes, offset).ok()?;
        Some(bytes)
    }

    fn next(&mut self, pos: &mut u64, end: u64) -> Option<Atom> {
        self.remaining = self.remaining.checked_sub(1)?;
        let head = self.read::<8>(*pos, end)?;
        let kind = head[4..].try_into().ok()?;
        let (header, length) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => (8, end - *pos),
            1 => (16, u64::from_be_bytes(self.read(*pos + 8, end)?)),
            length => (8, u64::from(length)),
        };
        if length < header || length > end - *pos {
            return None;
        }
        let atom = Atom {
            kind,
            body: *pos + header,
            end: *pos + length,
        };
        *pos = atom.end;
        Some(atom)
    }

    fn children(&mut self, container: Atom) -> Option<Vec<Atom>> {
        let mut atoms = Vec::new();
        let mut pos = container.body;
        while pos < container.end {
            atoms.push(self.next(&mut pos, container.end)?);
        }
        Some(atoms)
    }

    fn duration(&self, atom: Atom) -> Option<Option<f64>> {
        let (scale, ticks) = match self.read::<1>(atom.body, atom.end)?[0] {
            0 => {
                let scale = self
                    .read(atom.body + 12, atom.end)
                    .map(u32::from_be_bytes)?;
                let ticks = self
                    .read(atom.body + 16, atom.end)
                    .map(u32::from_be_bytes)?;
                if ticks == u32::MAX {
                    return Some(None);
                }
                (scale, u64::from(ticks))
            }
            1 => {
                let scale = self
                    .read(atom.body + 20, atom.end)
                    .map(u32::from_be_bytes)?;
                let ticks = self
                    .read(atom.body + 24, atom.end)
                    .map(u64::from_be_bytes)?;
                if ticks == u64::MAX {
                    return Some(None);
                }
                (scale, ticks)
            }
            _ => return None,
        };
        Some((scale != 0 && ticks != 0).then(|| ticks as f64 / f64::from(scale)))
    }

    fn movie_has_video(&mut self, movie: Atom) -> Option<bool> {
        let movie = self.children(movie)?;
        for atom in movie.iter().filter(|atom| &atom.kind == b"trak") {
            let track = self.children(*atom)?;
            let (Some(header), Some(media)) = (last(&track, b"tkhd"), last(&track, b"mdia")) else {
                continue;
            };
            let media = self.children(media)?;
            let (Some(handler), Some(duration)) = (last(&media, b"hdlr"), last(&media, b"mdhd"))
            else {
                continue;
            };
            if &self.read::<4>(handler.body + 8, handler.end)? != b"vide" {
                continue;
            }
            let offset = match self.read::<1>(header.body, header.end)?[0] {
                0 => 76,
                1 => 88,
                _ => return None,
            };
            let width = self
                .read(header.body + offset, header.end)
                .map(u32::from_be_bytes)?
                >> 16;
            let height = self
                .read(header.body + offset + 4, header.end)
                .map(u32::from_be_bytes)?
                >> 16;
            let mut duration = self.duration(duration)?;
            if duration.is_none()
                && let Some(header) = movie.iter().find(|atom| &atom.kind == b"mvhd")
            {
                duration = self.duration(*header)?;
            }
            if width > 0
                && height > 0
                && duration.is_some_and(|duration| (0.0..2147483648.0).contains(&duration))
            {
                return Some(true);
            }
        }
        Some(false)
    }

    fn video(&mut self, size: u64) -> Option<()> {
        let mut pos = 0;
        if &self.next(&mut pos, size)?.kind != b"ftyp" {
            return None;
        }
        while pos < size {
            let atom = self.next(&mut pos, size)?;
            if &atom.kind == b"moov" && self.movie_has_video(atom)? {
                return Some(());
            }
        }
        None
    }
}

fn last(atoms: &[Atom], kind: &[u8; 4]) -> Option<Atom> {
    atoms.iter().rfind(|atom| &atom.kind == kind).copied()
}

pub(super) fn valid(file: &File, size: u64) -> bool {
    Reader {
        file,
        remaining: 4096,
    }
    .video(size)
    .is_some()
}
