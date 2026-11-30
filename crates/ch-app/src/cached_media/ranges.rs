//! Strict single HTTP bytes range; arithmetic and emitted end are truthful.
const CHUNK:u64=1024*1024;
pub(super) fn parse(value:Option<&str>,size:u64)->Option<(u16,u64,u64,Option<String>)> {
    let Some(value)=value else {return Some((200,0,size,None));};
    if value.len()>256||size==0 {return None;}
    let value=value.strip_prefix("bytes=")?;let (first,last)=value.split_once('-')?;
    fn number(value:&str)->Option<u64> {if value.is_empty()||!value.bytes().all(|byte|byte.is_ascii_digit()) {return None;}value.parse().ok()}
    let (start,end)=if first.is_empty() {let count=number(last)?;if count==0 {return None;}(size.saturating_sub(count),size-1)}
        else {let start=number(first)?;let end=if last.is_empty() {size-1} else {number(last)?.min(size-1)};if start>=size||end<start {return None;}(start,end)};
    let end=end.min(start.checked_add(CHUNK-1)?);let length=end.checked_sub(start)?.checked_add(1)?;
    Some((206,start,length,Some(format!("bytes {start}-{end}/{size}"))))
}
