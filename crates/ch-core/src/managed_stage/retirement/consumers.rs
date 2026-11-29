//! Current bounded semantic veto. Clean extraction alone is not typed validity.
use super::{Error,Result,proof_error};
use crate::runtime::ExclusiveProof;
use ch_protocol::{dto::{Media,LinkPreview},methods::*};
use rusqlite::params;

const PAGE:i64=8;
const ROW_BYTES:i64=65_536;
#[derive(Clone,Copy)]
enum Shape {Media,Preview,Json,Outbox}
const MESSAGE:&[(&str,Shape)]=&[("media_json",Shape::Media),("link_preview_json",Shape::Preview),
    ("ext_json",Shape::Json),("reply_to_json",Shape::Json),("forward_from_json",Shape::Json),
    ("poll_json",Shape::Json),("location_json",Shape::Json),("contact_card_json",Shape::Json),
    ("dice_json",Shape::Json),("buttons_json",Shape::Json),("action_json",Shape::Json)];
struct Row {key:i64,values:Vec<Option<String>>,outbox:Option<(String,String)>}

pub(in crate::managed_stage) fn check(writer:&ExclusiveProof<'_>)->Result<()> {
    for (table,columns) in [("message",MESSAGE),("message_version",&[("media_json",Shape::Media)][..]),
        ("conversation",&[("ext_json",Shape::Json)][..]),("outbox",&[("params_json",Shape::Outbox)][..])] {
        let mut cursor=None;
        loop {
            let rows=writer.with_transaction(|scope|->Result<Vec<Row>> {
                let weight=columns.iter().map(|(column,_)|format!("coalesce(length(CAST({column} AS BLOB)),0)")).collect::<Vec<_>>().join("+");
                let values=columns.iter().map(|(column,_)|format!("CASE WHEN ({weight})<={ROW_BYTES} THEN {column} END"))
                    .collect::<Vec<_>>().join(",");
                let extra=if table=="outbox" {",CASE WHEN length(CAST(kind AS BLOB)) BETWEEN 1 AND 32 THEN kind END,
                    CASE WHEN length(CAST(method AS BLOB)) BETWEEN 1 AND 128 THEN method END"} else {""};
                let filter=if cursor.is_some() {"WHERE id>?1"} else {""};
                let sql=format!("SELECT id,({weight}),{values}{extra} FROM {table} {filter} ORDER BY id LIMIT {PAGE}");
                let mut statement=scope.transaction().prepare_cached(&sql).map_err(|_|Error::Storage)?;
                let mut query=if let Some(cursor)=cursor {statement.query(params![cursor])} else {statement.query([])}.map_err(|_|Error::Storage)?;
                let mut rows=Vec::new();
                while let Some(row)=query.next().map_err(|_|Error::Storage)? {
                    let key=row.get(0).map_err(|_|Error::Busy)?;
                    let bytes:i64=row.get(1).map_err(|_|Error::Busy)?;
                    if !(0..=ROW_BYTES).contains(&bytes) {return Err(Error::Busy);}
                    let values=(0..columns.len()).map(|n|row.get::<_,Option<String>>(n+2).map_err(|_|Error::Busy)).collect::<Result<Vec<_>>>()?;
                    let outbox=if table=="outbox" {
                        Some((row.get::<_,Option<String>>(columns.len()+2).map_err(|_|Error::Busy)?.ok_or(Error::Busy)?,
                            row.get::<_,Option<String>>(columns.len()+3).map_err(|_|Error::Busy)?.ok_or(Error::Busy)?))
                    } else {None};
                    rows.push(Row {key,values,outbox});
                }
                Ok(rows)
            }).map_err(proof_error)??;
            if rows.is_empty() {break;}
            for row in rows {
                for ((_,shape),raw) in columns.iter().zip(row.values) {
                    let Some(raw)=raw else {if matches!(shape,Shape::Outbox) {return Err(Error::Busy);}continue;};
                    let valid=match shape {
                        Shape::Media=>raw.trim_start().starts_with('{') && serde_json::from_str::<Media>(&raw).is_ok(),
                        Shape::Preview=>raw.trim_start().starts_with('{') && serde_json::from_str::<LinkPreview>(&raw).is_ok(),
                        Shape::Json=>serde_json::from_str::<serde_json::Value>(&raw).is_ok(),
                        Shape::Outbox=>row.outbox.as_ref().is_some_and(|(kind,method)|valid_outbox(kind,method,&raw)),
                    };
                    if !valid {return Err(Error::Busy);}
                }
                cursor=Some(row.key);
            }
        }
    }
    Ok(())
}
fn valid_outbox(kind:&str,method:&str,raw:&str)->bool {
    use crate::outbox::OutboxKind;
    if !raw.trim_start().starts_with('{') {return false;}
    let Some(kind)=OutboxKind::parse(kind) else {return false;};
    if method!=kind.method() {return false;}
    match kind {
        OutboxKind::SendText=>serde_json::from_str::<MessagesSendParams>(raw).is_ok(),
        OutboxKind::SendFile=>serde_json::from_str::<MessagesSendFileParams>(raw).is_ok(),
        OutboxKind::SendAlbum=>serde_json::from_str::<MessagesSendAlbumParams>(raw).is_ok(),
        OutboxKind::Forward=>serde_json::from_str::<MessagesForwardParams>(raw).is_ok(),
        OutboxKind::Edit=>serde_json::from_str::<MessagesEditParams>(raw).is_ok(),
        OutboxKind::Delete=>serde_json::from_str::<MessagesDeleteParams>(raw).is_ok(),
    }
}
