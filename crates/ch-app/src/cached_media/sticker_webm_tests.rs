//! Structural packets test the validator; the separate WebKit smoke uses real
//! VP9+alpha decoder packets. These bytes never claim decoder validity.
use super::*;
fn element(id:u64,body:impl AsRef<[u8]>)->Vec<u8> {
    let body=body.as_ref();let mut result=id.to_be_bytes().into_iter().skip_while(|b|*b==0).collect::<Vec<_>>();
    let size=(body.len() as u32|0x1000_0000).to_be_bytes();result.extend(size);result.extend(body);result
}
fn number(id:u64,n:u64)->Vec<u8> {element(id,n.to_be_bytes())}
fn track_bytes(codec:&[u8],kind:u64,width:u64)->Vec<u8> {track_video_extra(codec,kind,width,&[])}
fn track_video_extra(codec:&[u8],kind:u64,width:u64,extra:&[u8])->Vec<u8> {element(0xae,[number(0xd7,1),number(0x73c5,1),number(0x83,kind),element(0x86,codec),number(0x23e383,500_000_000),element(0xe0,[number(0xb0,width),number(0xba,512),number(0x53c0,1),extra.to_vec()].concat())].concat())}
fn file(codec:&[u8],kind:u64,width:u64,duration:f64,time:i16,extra:&[u8])->Vec<u8> {
    file_tracks(track_bytes(codec,kind,width),duration,time,extra)
}
fn file_tracks(tracks:Vec<u8>,duration:f64,time:i16,extra:&[u8])->Vec<u8> {
    let header=element(0x1a45dfa3,element(0x4282,b"webm"));
    let info=element(0x1549a966,[number(0x2ad7b1,1_000_000),element(0x4489,duration.to_be_bytes())].concat());
    let cluster=element(0x1f43b675,[number(0xe7,0),element(0xa3,[0x81,0,0,0x80,0x82]),element(0xa3,[0x81,time.to_be_bytes()[0],time.to_be_bytes()[1],0x80,0x82])].concat());
    [header,element(0x18538067,[info,element(0x1654ae6b,tracks),cluster,extra.to_vec()].concat())].concat()
}
pub(crate) fn fixture()->Vec<u8> {file(b"V_VP9",1,512,1000.0,500,&[])}
#[test]
fn whole_vp9_only_no_audio_dimensions_and_finite_duration_are_required() {
    assert!(recognize(&fixture()).is_ok());
    for bytes in [file(b"V_VP8",1,512,1000.0,500,&[]),file(b"V_AV1",1,512,1000.0,500,&[]),file(b"V_VP9",2,512,1000.0,500,&[]),file(b"V_VP9",1,513,1000.0,500,&[]),file(b"V_VP9",1,0,1000.0,500,&[]),file(b"V_VP9",1,512,f64::NAN,500,&[]),file(b"V_VP9",1,512,3001.0,500,&[]),file(b"V_VP9",1,512,1000.0,2000,&[]),file(b"V_VP9",1,512,1000.0,-1,&[])] {assert!(recognize(&bytes).is_err());}
    let audio=element(0x1654ae6b,track_bytes(b"A_OPUS",2,512));assert!(recognize(&file(b"V_VP9",1,512,1000.0,500,&audio)).is_err());
    let trailing_cluster=element(0x1f43b675,[number(0xe7,4000),element(0xa3,[0x81,0,0,0x80,0x82])].concat());assert!(recognize(&file(b"V_VP9",1,512,1000.0,500,&trailing_cluster)).is_err());
}
#[test]
fn complete_element_bounds_track_walk_lacing_depth_and_size_fail_closed() {
    let good=fixture();for n in 0..good.len() {assert!(recognize(&good[..n]).is_err(),"prefix {n}");}
    let mut trailing=good.clone();trailing.push(0);assert!(recognize(&trailing).is_err());
    let mut unknown=good.clone();unknown[4..8].fill(0xff);assert!(recognize(&unknown).is_err());
    let mut lace=good.clone();let flags=lace.windows(5).position(|w|w==[0x81,0,0,0x80,0x82]).unwrap()+3;lace[flags]|=2;assert!(recognize(&lace).is_err());
    let mut tree=element(0x4487,b"literal");for _ in 0..10 {tree=element(0x67c8,tree);}let deep=element(0x1254c367,tree);assert!(recognize(&file(b"V_VP9",1,512,1000.0,500,&deep)).is_err());
    let many=element(0x1254c367,element(0xec,[]).repeat(ELEMENTS));assert!(recognize(&file(b"V_VP9",1,512,1000.0,500,&many)).is_err());
    assert!(recognize(&vec![0;LIMIT+1]).is_err());assert!(recognize(b"{\"tgs\":true}").is_err());
}

#[test]
fn duplicate_or_contradictory_video_declarations_fail_closed() {
    for extra in [number(0x53c0,0),number(0x53c0,1),[number(0x9a,0),number(0x9a,1)].concat()] {
        let tracks=track_video_extra(b"V_VP9",1,512,&extra);
        assert!(recognize(&file_tracks(tracks,1000.0,500,&[])).is_err());
    }
    let tracks=[track_bytes(b"V_VP9",1,512),track_bytes(b"A_OPUS",2,512)].concat();
    assert!(recognize(&file_tracks(tracks,1000.0,500,&[])).is_err());
}
