//! Full bounded static-container recognition, not codec validity or authenticity.
use super::format::Format;
use crate::wire::{Failure,Result};
pub(super) const LIMIT:usize=2*1024*1024;
const PIXELS:u64=32_000_000;
fn be16(bytes:&[u8])->Option<u16> {Some(u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?))}
fn be32(bytes:&[u8])->Option<u32> {Some(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?))}
fn le32(bytes:&[u8])->Option<u32> {Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))}
fn pixels(width:u64,height:u64)->Option<()> {(width>0&&height>0&&width.checked_mul(height)?<=PIXELS).then_some(())}
fn crc(bytes:&[u8])->u32 {
    let mut value=!0u32;
    for byte in bytes {value^=u32::from(*byte);for _ in 0..8 {value=(value>>1)^if value&1==1 {0xedb8_8320}else{0};}}
    !value
}
fn png(bytes:&[u8])->Option<()> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {return None;}
    let mut position=8usize;let mut ihdr=false;let mut palette=false;let mut idat=false;let mut ended_data=false;let mut color=0;
    for _ in 0..4096 {
        let length=usize::try_from(be32(bytes.get(position..)?)?).ok()?;let tag=bytes.get(position+4..position+8)?;
        if !tag.iter().all(u8::is_ascii_alphabetic)||tag[2]&32!=0 {return None;}
        let begin=position.checked_add(8)?;let end=begin.checked_add(length)?;let body=bytes.get(begin..end)?;
        let next=end.checked_add(4)?;let expected=be32(bytes.get(end..next)?)?;
        if crc(bytes.get(position+4..end)?)!=expected {return None;}
        if !ihdr&&tag!=b"IHDR" {return None;}
        match tag {
            b"IHDR"=>{
                if ihdr||length!=13 {return None;}
                pixels(u64::from(be32(body)?),u64::from(be32(body.get(4..)?)?))?;
                color=body[9];let depth=body[8];
                if !match color {0=>matches!(depth,1|2|4|8|16),2|4|6=>matches!(depth,8|16),3=>matches!(depth,1|2|4|8),_=>false}
                    ||body[10]!=0||body[11]!=0||body[12]>1 {return None;}ihdr=true;
            },
            b"PLTE"=>{if palette||idat||length==0||length>768||!length.is_multiple_of(3)||matches!(color,0|4) {return None;}palette=true;},
            b"IDAT"=>{if ended_data||length==0||color==3&&!palette {return None;}idat=true;},
            b"IEND"=>return (idat&&length==0&&next==bytes.len()).then_some(()),
            b"acTL"|b"fcTL"|b"fdAT"=>return None,
            _=>{
                if tag[0]&32==0 {return None;}
                if idat {ended_data=true;}
            },
        }
        position=next;
    }
    None
}
fn webp(bytes:&[u8])->Option<()> {
    if bytes.get(..4)!=Some(b"RIFF")||bytes.get(8..12)!=Some(b"WEBP")||usize::try_from(le32(bytes.get(4..)?)?).ok()?.checked_add(8)?!=bytes.len() {return None;}
    let mut position=12usize;let mut canvas=None;let mut image=None;let mut extended=false;let mut alpha=false;
    for _ in 0..4096 {
        if position==bytes.len() {return image.filter(|size|canvas.is_none_or(|canvas|canvas==*size)).map(|_|());}
        let tag=bytes.get(position..position+4)?;let length=usize::try_from(le32(bytes.get(position+4..)?)?).ok()?;
        let begin=position.checked_add(8)?;let end=begin.checked_add(length)?;let body=bytes.get(begin..end)?;
        let next=end.checked_add(length&1)?;if next>bytes.len()||length&1==1&&bytes[end]!=0 {return None;}
        match tag {
            b"VP8X"=>{
                if extended||position!=12||length!=10||body[0]&0xc3!=0||body[1..4]!=[0,0,0] {return None;}
                let width=u32::from_le_bytes([body[4],body[5],body[6],0])+1;let height=u32::from_le_bytes([body[7],body[8],body[9],0])+1;
                pixels(u64::from(width),u64::from(height))?;canvas=Some((u64::from(width),u64::from(height)));extended=true;
            },
            b"VP8 "=>{
                if image.is_some()||length<10||body[0]&1!=0||body.get(3..6)!=Some(b"\x9d\x01\x2a") {return None;}
                let width=u16::from_le_bytes(body[6..8].try_into().ok()?)&0x3fff;let height=u16::from_le_bytes(body[8..10].try_into().ok()?)&0x3fff;
                pixels(u64::from(width),u64::from(height))?;image=Some((u64::from(width),u64::from(height)));
            },
            b"VP8L"=>{
                if image.is_some()||alpha||length<5||body[0]!=0x2f {return None;}let bits=le32(&body[1..])?;if bits>>29!=0 {return None;}
                let width=u64::from((bits&0x3fff)+1);let height=u64::from(((bits>>14)&0x3fff)+1);pixels(width,height)?;image=Some((width,height));
            },
            b"ALPH"=>{if !extended||alpha||image.is_some()||length==0 {return None;}alpha=true;},
            b"ANIM"|b"ANMF"=>return None,
            b"ICCP"|b"EXIF"|b"XMP "=>{if !extended {return None;}},
            _=>return None,
        }
        position=next;
    }
    None
}
fn jpeg(bytes:&[u8])->Option<()> {
    if bytes.get(..2)!=Some(b"\xff\xd8") {return None;}
    let mut position=2usize;let mut dimensions=None;let mut scanned=false;let mut entropy=false;
    for _ in 0..16384 {
        if entropy {
            loop {
                let byte=*bytes.get(position)?;position+=1;if byte!=255 {continue;}
                while bytes.get(position)==Some(&255) {position+=1;}
                let marker=*bytes.get(position)?;
                if marker==0||(0xd0..=0xd7).contains(&marker) {position+=1;continue;}
                position-=1;break;
            }
            entropy=false;
        }
        if bytes.get(position)!=Some(&255) {return None;}
        while bytes.get(position)==Some(&255) {position+=1;}
        let marker=*bytes.get(position)?;position+=1;
        if marker==0xd9 {return (scanned&&dimensions.is_some()&&position==bytes.len()).then_some(());}
        if matches!(marker,0|0xd8|0x01|0xd0..=0xd7) {return None;}
        let length=usize::from(be16(bytes.get(position..)?)?);if length<2 {return None;}
        let end=position.checked_add(length)?;let body=bytes.get(position+2..end)?;
        match marker {
            0xc0..=0xc2=>{
                if dimensions.is_some()||body.len()<6||body[0]!=8||!matches!(body[5],1|3|4)||body.len()!=6+3*usize::from(body[5]) {return None;}
                let height=u64::from(be16(&body[1..])?);let width=u64::from(be16(&body[3..])?);pixels(width,height)?;dimensions=Some((width,height));
            },
            0xda=>{
                if dimensions.is_none()||body.is_empty()||body[0]==0||body[0]>4||body.len()!=1+2*usize::from(body[0])+3 {return None;}
                scanned=true;entropy=true;
            },
            0xc4|0xdb|0xdd|0xe0..=0xef|0xfe=>{},
            _=>return None,
        }
        position=end;
    }
    None
}
pub(super) fn recognize(bytes:&[u8])->Result<Format> {
    if bytes.is_empty()||bytes.len()>LIMIT {return Err(Failure::Unsupported);}
    let mime=if png(bytes).is_some() {"image/png"}else if webp(bytes).is_some() {"image/webp"}else if jpeg(bytes).is_some() {"image/jpeg"}else{return Err(Failure::Unsupported);};
    Ok(Format {kind:"image",mime})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chunk(tag:&[u8;4],body:&[u8])->Vec<u8> {let mut out=(body.len() as u32).to_be_bytes().to_vec();out.extend(tag);out.extend(body);out.extend(crc(&out[4..]).to_be_bytes());out}
    fn png_file(width:u32,height:u32)->Vec<u8> {
        let mut bytes=b"\x89PNG\r\n\x1a\n".to_vec();let mut header=width.to_be_bytes().to_vec();header.extend(height.to_be_bytes());header.extend([8,6,0,0,0]);
        bytes.extend(chunk(b"IHDR",&header));bytes.extend(chunk(b"IDAT",&[0x78,0x9c,0x03,0,0,0,0,1]));bytes.extend(chunk(b"IEND",&[]));bytes
    }
    fn webp_file(chunks:Vec<(&[u8;4],Vec<u8>)>)->Vec<u8> {
        let mut bytes=b"RIFF\0\0\0\0WEBP".to_vec();for (tag,body) in chunks {bytes.extend(tag);bytes.extend((body.len() as u32).to_le_bytes());bytes.extend(&body);if body.len()&1==1 {bytes.push(0);}}
        let size=(bytes.len()-8) as u32;bytes[4..8].copy_from_slice(&size.to_le_bytes());bytes
    }
    fn vp8()->Vec<u8> {vec![0,0,0,0x9d,1,0x2a,1,0,1,0]}
    fn jpeg_file()->Vec<u8> {vec![255,216,255,192,0,11,8,0,1,0,1,1,1,0x11,0,255,218,0,8,1,1,0,0,63,0,0x12,255,0,0x34,255,217]}
    #[test]
    fn full_static_formats_require_container_end_and_positive_bounded_pixels() {
        assert_eq!(recognize(&png_file(1,1)).unwrap().mime,"image/png");assert_eq!(recognize(&webp_file(vec![(b"VP8 ",vp8())])).unwrap().mime,"image/webp");assert_eq!(recognize(&jpeg_file()).unwrap().mime,"image/jpeg");
        for bytes in [png_file(0,1),png_file(10000,10000),vec![],vec![0;LIMIT+1]] {assert!(recognize(&bytes).is_err());}
        for mut bytes in [png_file(1,1),jpeg_file(),webp_file(vec![(b"VP8 ",vp8())])] {bytes.pop();assert!(recognize(&bytes).is_err());}
        let mut trailing=png_file(1,1);trailing.push(0);assert!(recognize(&trailing).is_err());let mut jpeg=jpeg_file();jpeg.extend([0,0]);assert!(recognize(&jpeg).is_err());
    }
    #[test]
    fn png_scans_all_chunks_crc_and_animation_after_data_not_just_header() {
        for tag in [b"acTL",b"fcTL",b"fdAT"] {let mut bytes=png_file(1,1);let at=bytes.len()-12;bytes.splice(at..at,chunk(tag,&[0;8]));assert!(recognize(&bytes).is_err());}
        let mut bad=png_file(1,1);bad[30]^=1;assert!(recognize(&bad).is_err());
        let mut ancillary=png_file(1,1);let at=ancillary.len()-12;ancillary.splice(at..at,chunk(b"tEXt",b"Literal metadata"));assert!(recognize(&ancillary).is_ok());
        let at=ancillary.len()-12;ancillary.splice(at..at,chunk(b"IDAT",b"nonconsecutive"));assert!(recognize(&ancillary).is_err());
        let mut duplicate=png_file(1,1);duplicate.splice(33..33,chunk(b"IHDR",&[0;13]));assert!(recognize(&duplicate).is_err());
    }
    #[test]
    fn webp_scans_suffix_animation_canvas_and_duplicate_images() {
        assert!(recognize(&webp_file(vec![(b"VP8 ",vp8()),(b"ANIM",vec![0;6])])).is_err());
        assert!(recognize(&webp_file(vec![(b"VP8 ",vp8()),(b"ANMF",vec![0;16])])).is_err());
        assert!(recognize(&webp_file(vec![(b"VP8 ",vp8()),(b"VP8 ",vp8())])).is_err());
        let canvas=vec![0,0,0,0,0,0,0,0,0,0];assert!(recognize(&webp_file(vec![(b"VP8X",canvas.clone()),(b"VP8 ",vp8())])).is_ok());
        let mut mismatched=canvas.clone();mismatched[4]=1;assert!(recognize(&webp_file(vec![(b"VP8X",mismatched),(b"VP8 ",vp8())])).is_err());
        let mut animated=canvas;animated[0]=2;assert!(recognize(&webp_file(vec![(b"VP8X",animated),(b"VP8 ",vp8())])).is_err());
    }
    #[test]
    fn jpeg_scans_entropy_to_exact_eoi_and_rejects_bad_lengths_or_second_frame() {
        let mut bad=jpeg_file();bad[4..6].copy_from_slice(&1u16.to_be_bytes());assert!(recognize(&bad).is_err());
        let mut repeated=jpeg_file();let frame=repeated[2..15].to_vec();repeated.splice(15..15,frame);assert!(recognize(&repeated).is_err());
        let mut huge=jpeg_file();huge[7..11].copy_from_slice(&[255,255,255,255]);assert!(recognize(&huge).is_err());
        let mut second=jpeg_file();second.extend(jpeg_file());assert!(recognize(&second).is_err());
    }
}
