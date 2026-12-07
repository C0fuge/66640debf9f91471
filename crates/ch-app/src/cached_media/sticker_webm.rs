//! Whole bounded ordinary VP9 WebM validation. No decoder or path authority.
use super::{format::Format,Failure,Result};
const LIMIT:usize=8*1024*1024;
const ELEMENTS:usize=32768;
struct Element<'a> {id:u64,body:&'a [u8]}
struct Walk {count:usize}
fn vint(bytes:&[u8],id:bool)->Option<(u64,usize,bool)> {
    let first=*bytes.first()?;let n=first.leading_zeros() as usize+1;
    if n>8||id&&n>4 {return None;}
    let mut value=u64::from(if id {first}else{first&((1u8<<(8-n))-1)});
    for byte in bytes.get(1..n)? {value=(value<<8)|u64::from(*byte);}
    Some((value,n,!id&&value==(1u64<<(7*n))-1))
}
impl Walk {
    fn next<'a>(&mut self,bytes:&mut &'a [u8],segment:bool)->Option<Element<'a>> {
        self.count+=1;if self.count>ELEMENTS {return None;}
        let (id,n,_)=vint(bytes,true)?;let (size,m,unknown)=vint(bytes.get(n..)?,false)?;
        let header=n+m;if unknown&&!(segment&&id==0x18538067) {return None;}
        let end=if unknown {bytes.len()}else{header.checked_add(usize::try_from(size).ok()?)?};
        let body=bytes.get(header..end)?;*bytes=bytes.get(end..)?;Some(Element {id,body})
    }
    // Walk ancillary trees too: opaque codec packets and scalar values are the
    // only leaves. No unbounded depth or hidden Track/Cluster is accepted here.
    fn ancillary(&mut self,mut bytes:&[u8],depth:usize)->Option<()> {
        if depth>8 {return None;}
        while !bytes.is_empty() {let e=self.next(&mut bytes,false)?;match e.id {
            0x4dbb|0xbb|0xb7|0x7373|0x63c0|0x67c8=>self.ancillary(e.body,depth+1)?,
            0x53ab|0x53ac|0xb3|0xf7|0xf1|0xf0|0xb2|0x5378|0xea|0x63c5|0x68ca|0x63ca|0x63c4|0x63c6|0x63c9|0x45a3|0x447a|0x4484|0x4487|0x4485|0xec|0xbf=>{},
            _=>return None,
        }}Some(())
    }
}
fn uint(bytes:&[u8])->Option<u64> {if bytes.is_empty()||bytes.len()>8 {return None;}Some(bytes.iter().fold(0,|v,b|(v<<8)|u64::from(*b)))}
fn float(bytes:&[u8])->Option<f64> {let v=match bytes.len() {4=>f32::from_be_bytes(bytes.try_into().ok()?) as f64,8=>f64::from_be_bytes(bytes.try_into().ok()?),_=>return None};v.is_finite().then_some(v)}
fn once<T>(slot:&mut Option<T>,value:T)->Option<()> {if slot.is_some() {return None;}*slot=Some(value);Some(())}
struct Track {number:u64,frame_ns:Option<u64>}
fn track(walk:&mut Walk,mut bytes:&[u8],emoji:bool)->Option<Track> {
    let (mut number,mut kind,mut codec,mut video,mut frame)=(None,None,None,None,None);
    while !bytes.is_empty() {let e=walk.next(&mut bytes,false)?;match e.id {
        0xd7=>once(&mut number,uint(e.body)?)?,0x83=>once(&mut kind,uint(e.body)?)?,
        0x86=>once(&mut codec,e.body)?,0x23e383=>once(&mut frame,uint(e.body)?)?,
        0xe0=>{
            let mut body=e.body;let (mut width,mut height,mut alpha,mut interlace)=(None,None,None,None);
            while !body.is_empty() {let v=walk.next(&mut body,false)?;match v.id {
                0xb0=>once(&mut width,uint(v.body)?)?,0xba=>once(&mut height,uint(v.body)?)?,
                // Display/crop metadata cannot contradict the coded canvas.
                0x54b0|0x54ba|0x54b2|0x54b3|0x54aa|0x54bb|0x54cc|0x54dd=>return None,
                0x53c0=>{let value=uint(v.body)?;if value>1 {return None;}once(&mut alpha,value)?;}, // AlphaMode
                0x9a=>{let value=uint(v.body)?;if value>2 {return None;}once(&mut interlace,value)?;}, // interlace declaration
                0x9d|0x53b8|0x2eb524|0xec|0xbf=>{},
                _=>return None,
            }}
            let (w,h)=(width?,height?);if if emoji {w!=100||h!=100}else{w==0||h==0||w>512||h>512||w!=512&&h!=512} {return None;}
            once(&mut video,(w,h))?;
        },
        // These are scalar ordinary track attributes. ContentEncodings, audio,
        // track operations, codec private/configuration and unknown codecs fail.
        0x73c5|0x88|0x55aa|0x9c|0x536e|0x22b59c|0x22b59d|0x258688|0x56aa|0x56bb|0xec|0xbf=>{},
        0xb9=>{if uint(e.body)?!=1 {return None;}},
        _=>return None,
    }}
    let number=number?;if number==0||kind?!=1||codec?!=b"V_VP9"||video.is_none()||frame.is_some_and(|v|v==0||v>3_000_000_000) {return None;}
    Some(Track {number,frame_ns:frame})
}
fn block(bytes:&[u8],base:u64,track:&Track)->Option<i64> {
    let (number,n,unknown)=vint(bytes,false)?;if unknown||number!=track.number {return None;}
    let header=bytes.get(n..n+3)?;if header[2]&0x06!=0||bytes.len()<=n+3 {return None;} // no lacing
    let time=i64::try_from(base).ok()?.checked_add(i64::from(i16::from_be_bytes([header[0],header[1]])))?;
    (time>=0).then_some(time)
}
fn additions(walk:&mut Walk,mut bytes:&[u8])->Option<()> {
    while !bytes.is_empty() {let e=walk.next(&mut bytes,false)?;if e.id!=0xa6 {return None;}
        let mut body=e.body;let (mut id,mut data)=(None,None);
        while !body.is_empty() {let e=walk.next(&mut body,false)?;match e.id {0xee=>once(&mut id,uint(e.body)?)?,0xa5=>once(&mut data,e.body)?,_=>return None}}
        if id.unwrap_or(1)!=1||data?.is_empty() {return None;}
    }Some(())
}
fn cluster(walk:&mut Walk,mut bytes:&[u8],track:&Track,scale:u64,max:&mut f64,frames:&mut usize)->Option<()> {
    let mut timestamp=None;
    while !bytes.is_empty() {let e=walk.next(&mut bytes,false)?;match e.id {
        0xe7=>once(&mut timestamp,uint(e.body)?)?,
        0xa3=>{let t=block(e.body,timestamp?,track)? as f64*scale as f64;*max=max.max(t+track.frame_ns.unwrap_or(0) as f64);*frames+=1;},
        0xa0=>{
            let mut body=e.body;let (mut packet,mut duration)=(None,None);
            while !body.is_empty() {let e=walk.next(&mut body,false)?;match e.id {
                0xa1=>once(&mut packet,e.body)?,0x9b=>once(&mut duration,uint(e.body)?)?,
                0x75a1=>additions(walk,e.body)?,0xfb|0xfa|0xa4|0x75a2|0xec|0xbf=>{},_=>return None,
            }}
            let t=block(packet?,timestamp?,track)? as f64*scale as f64;
            let end=t+duration.map(|v|v as f64*scale as f64).unwrap_or(track.frame_ns.unwrap_or(0) as f64);if !end.is_finite() {return None;}*max=max.max(end);*frames+=1;
        },
        0xa7|0xab|0xec|0xbf=>{},_=>return None,
    }}timestamp?;Some(())
}
fn validate(bytes:&[u8],emoji:bool)->Option<()> {
    if bytes.is_empty()||bytes.len()>LIMIT {return None;}
    let mut walk=Walk {count:0};let mut rest=bytes;let header=walk.next(&mut rest,false)?;if header.id!=0x1a45dfa3||header.body.len()>4096 {return None;}
    let mut body=header.body;let mut doctype=None;
    while !body.is_empty() {let e=walk.next(&mut body,false)?;match e.id {
        0x4282=>once(&mut doctype,e.body)?,
        0x4286|0x42f7=>{if uint(e.body)?!=1 {return None;}},
        0x42f2=>{if uint(e.body)?!=4 {return None;}},0x42f3=>{if uint(e.body)?!=8 {return None;}},
        0x4287|0x4285=>{if !(1..=4).contains(&uint(e.body)?) {return None;}},0xec|0xbf=>{},_=>return None,
    }}
    if doctype?!=b"webm" {return None;}
    let segment=walk.next(&mut rest,true)?;if segment.id!=0x18538067||!rest.is_empty() {return None;}
    let mut body=segment.body;let (mut info,mut tracks)=(None,None);let mut clusters=Vec::new();
    while !body.is_empty() {let e=walk.next(&mut body,false)?;match e.id {
        0x1549a966=>once(&mut info,e.body)?,0x1654ae6b=>once(&mut tracks,e.body)?,
        0x1f43b675=>{if clusters.len()>=1024 {return None;}clusters.push(e.body);},
        0x114d9b74|0x1c53bb6b|0x1254c367=>walk.ancillary(e.body,1)?,0xec|0xbf=>{},_=>return None,
    }}
    let mut body=info?;let (mut scale,mut duration)=(None,None);
    while !body.is_empty() {let e=walk.next(&mut body,false)?;match e.id {
        0x2ad7b1=>once(&mut scale,uint(e.body)?)?,0x4489=>once(&mut duration,float(e.body)?)?,
        0x4d80|0x5741|0x4461|0x73a4|0x7384|0xec|0xbf=>{},_=>return None,
    }}
    let scale=scale.unwrap_or(1_000_000);if scale==0||scale>1_000_000_000 {return None;}
    let duration=duration?*scale as f64;if !duration.is_finite()||duration<=0.0||duration>3_000_000_000.0 {return None;}
    let mut body=tracks?;let mut video=None;
    while !body.is_empty() {let e=walk.next(&mut body,false)?;match e.id {0xae=>once(&mut video,track(&mut walk,e.body,emoji)?)?,0xec|0xbf=>{},_=>return None}}
    let video=video?;let (mut observed,mut frames)=(0.0,0);
    for bytes in clusters {cluster(&mut walk,bytes,&video,scale,&mut observed,&mut frames)?;}
    // A stated short Duration cannot conceal later packets. Packet timestamps
    // are observed across every Cluster, including trailing non-first clusters.
    if frames==0||observed>duration+scale as f64||observed>3_000_000_000.0 {return None;}
    Some(())
}
pub(super) fn recognize(bytes:&[u8])->Result<Format> {
    validate(bytes,false).ok_or(Failure::Unsupported)?;Ok(Format {kind:"video",mime:"video/webm"})
}

pub(super) fn recognize_emoji(bytes:&[u8])->Result<Format> {
    validate(bytes,true).ok_or(Failure::Unsupported)?;Ok(Format {kind:"video",mime:"video/webm"})
}

#[cfg(test)]
#[path="sticker_webm_tests.rs"]
pub(super) mod tests;
