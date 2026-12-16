//! Small bounded container/header recognition, not codec validity or authenticity.
use crate::wire::{Failure,Result};
use ch_protocol::dto::Media;
const PIXELS:u64=32_000_000;
#[derive(Clone,Copy)]
pub(super) struct Format {pub(super) kind:&'static str,pub(super) mime:&'static str}
fn u16be(bytes:&[u8])->Option<u16> {Some(u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?))}
fn u32be(bytes:&[u8])->Option<u32> {Some(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?))}
fn u32le(bytes:&[u8])->Option<u32> {Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))}
fn pixels(width:u64,height:u64)->Option<()> {if width==0||height==0||width.checked_mul(height)?>PIXELS {None}else{Some(())}}
fn image(mime:&'static str,width:u64,height:u64)->Option<Format> {pixels(width,height)?;Some(Format {kind:"image",mime})}
fn raster(bytes:&[u8],size:u64)->Option<Format> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.len()<33||bytes.get(8..16)!=Some(b"\x00\x00\x00\x0dIHDR") {return None;}
        return image("image/png",u64::from(u32be(bytes.get(16..)?)?),u64::from(u32be(bytes.get(20..)?)?));
    }
    if bytes.starts_with(b"\xff\xd8") {
        let mut position=2;let mut markers=0;
        while position<bytes.len()&&markers<256 {
            markers+=1;if bytes.get(position)!=Some(&255) {return None;}
            while bytes.get(position)==Some(&255) {position+=1;}
            let marker=*bytes.get(position)?;position+=1;
            if marker==0xda||marker==0xd9||marker==0 {return None;}
            if marker==0x01||(0xd0..=0xd7).contains(&marker) {continue;}
            let length=usize::from(u16be(bytes.get(position..)?)?);if length<2 {return None;}
            let end=position.checked_add(length)?;let segment=bytes.get(position..end)?;
            if matches!(marker,0xc0|0xc1|0xc2|0xc3|0xc5|0xc6|0xc7|0xc9|0xca|0xcb|0xcd|0xce|0xcf) {
                if length<8 {return None;}
                return image("image/jpeg",u64::from(u16be(segment.get(5..)?)?),u64::from(u16be(segment.get(3..)?)?));
            }
            position=end;
        }
        return None;
    }
    if bytes.get(..4)==Some(b"RIFF")&&bytes.get(8..12)==Some(b"WEBP") {return webp(bytes,size);}

    None
}
fn webp(bytes:&[u8],size:u64)->Option<Format> {
    if u64::from(u32le(bytes.get(4..)?)?).checked_add(8)?!=size {return None;}
    let mut position=12usize;let mut canvas=None;
    for _ in 0..64 {
        let chunk=bytes.get(position..position.checked_add(4)?)?;
        let length=u32le(bytes.get(position.checked_add(4)?..)?)?;
        let begin=position.checked_add(8)?;
        if (begin as u64).checked_add(u64::from(length))?>size {return None;}
        let dimensions=if chunk==b"VP8 "&&length>=10 {
            if bytes.get(begin+3..begin+6)!=Some(b"\x9d\x01\x2a") {return None;}
            let width=u16::from_le_bytes(bytes.get(begin+6..begin+8)?.try_into().ok()?)&0x3fff;
            let height=u16::from_le_bytes(bytes.get(begin+8..begin+10)?.try_into().ok()?)&0x3fff;
            Some((u64::from(width),u64::from(height)))
        } else if chunk==b"VP8L"&&length>=5 {
            if bytes.get(begin)!=Some(&0x2f) {return None;}
            let bits=u32le(bytes.get(begin+1..)?)?;if bits>>29!=0 {return None;}
            Some((u64::from((bits&0x3fff)+1),u64::from(((bits>>14)&0x3fff)+1)))
        } else {None};
        if let Some((width,height))=dimensions {
            if canvas.is_some_and(|actual|actual!=(width,height)) {return None;}
            return image("image/webp",width,height);
        }
        if chunk==b"VP8X" {
            if length!=10||canvas.is_some()||bytes.get(begin)?&0x02!=0 {return None;}
            let width=u32::from_le_bytes([*bytes.get(begin+4)?,*bytes.get(begin+5)?,*bytes.get(begin+6)?,0])+1;
            let height=u32::from_le_bytes([*bytes.get(begin+7)?,*bytes.get(begin+8)?,*bytes.get(begin+9)?,0])+1;
            pixels(u64::from(width),u64::from(height))?;canvas=Some((u64::from(width),u64::from(height)));
        }
        if matches!(chunk,b"ANIM"|b"ANMF") {return None;}
        position=begin.checked_add(usize::try_from(length).ok()?)?.checked_add((length&1) as usize)?;
    }
    None
}
fn wave(bytes:&[u8],size:u64)->bool {
    let valid=||->Option<()> {
        if bytes.get(..4)!=Some(b"RIFF")||bytes.get(8..12)!=Some(b"WAVE")||u64::from(u32le(bytes.get(4..)?)?).checked_add(8)?!=size {return None;}
        let mut position=12usize;let mut format=false;
        for _ in 0..64 {
            let tag=bytes.get(position..position+4)?;let length=u64::from(u32le(bytes.get(position+4..)?)?);let begin=position.checked_add(8)?;
            if (begin as u64).checked_add(length)?>size {return None;}
            if tag==b"fmt " {
                if length<16 {return None;}let body=bytes.get(begin..begin+16)?;
                let encoding=u16::from_le_bytes(body[..2].try_into().ok()?);let channels=u16::from_le_bytes(body[2..4].try_into().ok()?);
                let rate=u32le(&body[4..])?;
                if !matches!(encoding,1|3|0xfffe)||!(1..=8).contains(&channels)||!(1..=384000).contains(&rate) {return None;}format=true;
            }
            if tag==b"data" {return format.then_some(());}
            position=begin.checked_add(usize::try_from(length).ok()?)?.checked_add((length&1) as usize)?;
        }
        None
    };valid().is_some()
}
fn mp3(bytes:&[u8])->bool {
    let header=if bytes.starts_with(b"ID3") {
        if bytes.len()<10||!matches!(bytes[3],2..=4)||bytes[6..10].iter().any(|byte|byte&128!=0) {return false;}
        let size=bytes[6..10].iter().fold(0usize,|size,byte|(size<<7)|usize::from(*byte));
        let footer=if bytes[3]==4&&bytes[5]&0x10!=0 {10}else{0};let Some(start)=10usize.checked_add(size).and_then(|n|n.checked_add(footer)) else {return false;};
        let Some(header)=bytes.get(start..) else {return false;};header
    } else {bytes};
    header.len()>=4&&header[0]==255&&header[1]&0xe0==0xe0&&(header[1]>>3)&3!=1&&(header[1]>>1)&3!=0
        &&(1..=14).contains(&(header[2]>>4))&&(header[2]>>2)&3!=3
}
fn ogg(bytes:&[u8])->bool {
    if bytes.get(..5)!=Some(b"OggS\0")||bytes.len()<27||bytes[5]&2==0 {return false;}
    let segments=usize::from(bytes[26]);let Some(table)=bytes.get(27..27+segments) else {return false;};
    let length=table.iter().take_while(|byte|**byte==255).count()*255;
    let remainder=table.iter().find(|byte|**byte!=255).map(|byte|usize::from(*byte));let Some(length)=remainder.and_then(|n|length.checked_add(n)) else {return false;};
    let begin=27+segments;let Some(packet)=bytes.get(begin..begin+length) else {return false;};
    packet.starts_with(b"OpusHead")||packet.starts_with(b"\x01vorbis")||packet.starts_with(b"Speex   ")||packet.starts_with(b"\x7fFLAC")
}
pub(crate) fn matches_audio_extension(extension: &str, bytes: &[u8], size: u64) -> bool {
    match extension {
        "wav" => wave(bytes, size),
        "ogg" | "oga" => ogg(bytes),
        "mp3" => mp3(bytes),
        "flac" => {
            // A native FLAC stream starts with its required STREAMINFO block.
            size > 42 && bytes.starts_with(b"fLaC") && bytes.get(4).is_some_and(|b| b & 0x7f == 0)
                && bytes.get(5..8) == Some(b"\x00\x00\x22")
        }
        _ => false,
    }
}
fn mp4(bytes:&[u8],size:u64, allow_audio_brand:bool)->bool {
    let mut position=0usize;
    for _ in 0..16 {
        let Some(header)=bytes.get(position..position.saturating_add(8)) else {return false;};
        let Some(length)=u32be(header).map(u64::from) else {return false;};
        if length<8||(position as u64).checked_add(length).is_none_or(|end|end>size) {return false;}
        if &header[4..8]==b"ftyp" {
            if !(16..=4096).contains(&length)||!length.is_multiple_of(4) {return false;}
            let Some(box_bytes)=usize::try_from(length).ok().and_then(|length|bytes.get(position..position+length)) else {return false;};
            let video_brands=[b"isom",b"iso2",b"iso4",b"iso5",b"iso6",b"mp41",b"mp42",b"avc1",b"M4V ",b"dash"];
            let recognized=|brand:&[u8;4]|video_brands.contains(&brand)||allow_audio_brand&&brand==b"M4A ";
            return recognized(box_bytes[8..12].try_into().unwrap())
                ||box_bytes[16..].as_chunks::<4>().0.iter().any(recognized);
        }
        if !matches!(&header[4..8],b"free"|b"skip"|b"wide") {return false;}
        let Some(next)=usize::try_from(length).ok().and_then(|length|position.checked_add(length)) else {return false;};position=next;
    }
    false
}
/// Saved GIF files use a complete bounded MP4 box sequence. This is a
/// container check; the media decoder remains responsible for video validity.
#[cfg(target_os = "linux")]
pub(super) fn saved_gif_mp4(bytes: &[u8]) -> Result<Format> {
    if !mp4(bytes, bytes.len() as u64, false) {
        return Err(Failure::Unsupported);
    }
    let mut remaining = bytes;
    let (mut types, mut media, mut metadata) = (false, false, false);
    for _ in 0..512 {
        let header = remaining.get(..8).ok_or(Failure::Unsupported)?;
        let length = usize::try_from(u32be(header).ok_or(Failure::Unsupported)?).map_err(|_| Failure::Unsupported)?;
        if !(8..=remaining.len()).contains(&length) {
            return Err(Failure::Unsupported);
        }
        match &header[4..8] {
            b"ftyp" if types => return Err(Failure::Unsupported),
            b"ftyp" => types = true,
            b"mdat" if length > 8 => media = true,
            b"moov" if length > 8 => metadata = true,
            _ => {}
        }
        remaining = &remaining[length..];
        if remaining.is_empty() {
            if types && media && metadata {
                return Ok(Format { kind: "video", mime: "video/mp4" });
            }
            break;
        }
    }
    Err(Failure::Unsupported)
}
fn vint(bytes:&[u8],id:bool)->Option<(u64,usize)> {
    let first=*bytes.first()?;let count=(first.leading_zeros()+1) as usize;if count>8||id&&count>4 {return None;}
    let mut value=u64::from(if id {first}else{first&((1u8<<(8-count))-1)});
    for byte in bytes.get(1..count)? {value=(value<<8)|u64::from(*byte);}Some((value,count))
}
fn webm(bytes:&[u8])->bool {
    let check=||->Option<()> {
        if bytes.get(..4)!=Some(b"\x1a\x45\xdf\xa3") {return None;}
        let (size,used)=vint(bytes.get(4..)?,false)?;let mut position=4+used;let end=position.checked_add(usize::try_from(size).ok()?)?;
        if end>bytes.len()||end>4096 {return None;}
        let mut found=false;
        for _ in 0..64 {
            if position==end {break;}
            let (id,count)=vint(bytes.get(position..end)?,true)?;position+=count;
            let (length,count)=vint(bytes.get(position..end)?,false)?;position+=count;
            let next=position.checked_add(usize::try_from(length).ok()?)?;let body=bytes.get(position..next)?;if next>end {return None;}
            if id==0x4282 {if body!=b"webm" {return None;}found=true;}position=next;
        }
        if !found||position!=end||bytes.get(end..end+4)!=Some(b"\x18\x53\x80\x67") {return None;}Some(())
    };check().is_some()
}
pub(super) fn recognize(bytes:&[u8],size:u64,media:&Media)->Result<Format> {
    let kind=media.kind.as_str();
    let format=if let Some(image)=raster(bytes,size) {image}
        else if wave(bytes,size) {Format {kind:"audio",mime:"audio/wav"}}
        else if ogg(bytes) {Format {kind:"audio",mime:"audio/ogg"}}
        else if mp3(bytes) {Format {kind:"audio",mime:"audio/mpeg"}}
        else if mp4(bytes,size,true) {if matches!(kind,"music"|"voice") {Format {kind:"audio",mime:"audio/mp4"}}else{Format {kind:"video",mime:"video/mp4"}}}
        else if webm(bytes) {if matches!(kind,"music"|"voice") {Format {kind:"audio",mime:"audio/webm"}}else{Format {kind:"video",mime:"video/webm"}}}
        else {return Err(Failure::Unsupported);};
    let agrees=match kind {"photo"=>format.kind=="image","voice"|"music"=>format.kind=="audio","video"|"video_note"|"gif"=>format.kind=="video","document"|"other"|"sticker"=>true,_=>false};
    if !agrees {return Err(Failure::Unsupported);}
    if let Some(declared)=media.mime.as_deref() {
        let canonical=match declared {"image/jpg"=>"image/jpeg","audio/x-wav"|"audio/wave"=>"audio/wav","audio/mp3"=>"audio/mpeg","audio/x-m4a"=>"audio/mp4",other=>other};
        if canonical!=format.mime {return Err(Failure::Unsupported);}
    }
    Ok(format)
}
