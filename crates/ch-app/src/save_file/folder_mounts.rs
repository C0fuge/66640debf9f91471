//! A bind mount can alias a private subtree without putting its root inode on
//! the selected path. Compare filesystem-relative paths from this mount namespace.

use super::{Result, SaveFileError};
use std::{
    ffi::OsStr,
    fs::File,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const MAX_MOUNTINFO: u64 = 4 << 20;

struct Mount<'a> {
    device: &'a [u8],
    root: PathBuf,
    point: PathBuf,
}

pub(super) fn private_alias(path: &Path, private: &[PathBuf]) -> Result<bool> {
    let mut bytes = Vec::new();
    File::open("/proc/self/mountinfo")
        .and_then(|file| file.take(MAX_MOUNTINFO + 1).read_to_end(&mut bytes))
        .map_err(|_| SaveFileError::Unavailable)?;
    if bytes.len() as u64 > MAX_MOUNTINFO {
        return Err(SaveFileError::Unavailable);
    }
    overlaps(&bytes, path, private).ok_or(SaveFileError::Unavailable)
}

fn overlaps(bytes: &[u8], path: &Path, private: &[PathBuf]) -> Option<bool> {
    let mounts: Vec<_> = bytes
        .strip_suffix(b"\n")
        .unwrap_or(bytes)
        .split(|&byte| byte == b'\n')
        .map(parse_mount)
        .collect::<Option<_>>()?;
    let selected = coordinates(&mounts, path);
    if selected.is_empty() {
        return None;
    }
    for root in private {
        let root_coordinates = coordinates(&mounts, root);
        let nested_mounts = mounts
            .iter()
            .filter(|mount| mount.point.starts_with(root))
            .map(|mount| (mount.device, mount.root.clone()));
        if root_coordinates
            .into_iter()
            .chain(nested_mounts)
            .any(|(device, root)| {
                selected.iter().any(|(selected_device, path)| {
                    *selected_device == device && path.starts_with(&root)
                })
            })
        {
            return Some(true);
        }
    }
    Some(false)
}

fn coordinates<'a>(mounts: &[Mount<'a>], path: &Path) -> Vec<(&'a [u8], PathBuf)> {
    let deepest = mounts
        .iter()
        .filter(|mount| path.starts_with(&mount.point))
        .map(|mount| mount.point.as_os_str().len())
        .max();
    mounts
        .iter()
        .filter(|mount| Some(mount.point.as_os_str().len()) == deepest)
        .filter_map(|mount| {
            let suffix = path.strip_prefix(&mount.point).ok()?;
            Some((mount.device, mount.root.join(suffix)))
        })
        .collect()
}

fn parse_mount(line: &[u8]) -> Option<Mount<'_>> {
    let mut fields = line.split(|&byte| byte == b' ').skip(2);
    Some(Mount {
        device: fields.next()?,
        root: unescape(fields.next()?)?,
        point: unescape(fields.next()?)?,
    })
}

fn unescape(field: &[u8]) -> Option<PathBuf> {
    let mut output = Vec::with_capacity(field.len());
    let mut cursor = 0;
    while let Some(&byte) = field.get(cursor) {
        cursor += 1;
        if byte != b'\\' {
            output.push(byte);
            continue;
        }
        let decoded = match field.get(cursor..cursor + 3)? {
            b"040" => b' ',
            b"011" => b'\t',
            b"012" => b'\n',
            b"134" => b'\\',
            _ => return None,
        };
        output.push(decoded);
        cursor += 3;
    }
    let path = PathBuf::from(OsStr::from_bytes(&output));
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_aliases_of_private_subtrees_and_nested_mounts_are_excluded() {
        let mounts = b"11 1 0:18 / / rw - overlay overlay rw\n\
            12 11 0:18 /home/user/private/cache /home/user/cache-view rw - overlay overlay rw\n\
            13 11 8:10 /vault /home/user/private/disk rw - ext4 device rw\n\
            14 11 8:10 /vault/profile\\040one /media/alias rw - ext4 device rw\n\
            15 11 8:11 / /media/external rw - ext4 device rw\n";
        let private = [PathBuf::from("/home/user/private")];
        assert_eq!(
            overlaps(mounts, Path::new("/home/user/cache-view/account"), &private),
            Some(true)
        );
        assert_eq!(
            overlaps(mounts, Path::new("/media/alias/downloads"), &private),
            Some(true)
        );
        assert_eq!(
            overlaps(mounts, Path::new("/media/external/folder"), &private),
            Some(false)
        );
        assert_eq!(
            overlaps(mounts, Path::new("/home/user/downloads"), &private),
            Some(false)
        );
    }
}
