use super::{Error, MAX_BYTES, RecordingKind, Result};
fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}
use serde::{Deserialize, Serialize};
use std::{fs::Metadata, os::unix::fs::MetadataExt, path::PathBuf};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub account: String,
    pub plugin: String,
    pub account_created: i64,
    pub chat: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub topic: Option<String>,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Owner {
    pub account: String,
    pub plugin: String,
    pub account_created: i64,
    pub uploads: PathBuf,
}
impl Owner {
    pub fn matches(&self, scope: &Scope) -> bool {
        self.account == scope.account
            && self.plugin == scope.plugin
            && self.account_created == scope.account_created
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub caption: String,
    pub as_file: bool,
    pub spoiler: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_at: Option<ch_protocol::common::Timestamp>,
    // Keep the persisted key used by existing recording claims.
    #[serde(default, rename = "voice_reply", skip_serializing_if = "Option::is_none")]
    pub reply: Option<StagedReply>,
}

/// Exact cached incoming/outgoing message selected from History.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedReply {
    row_id: i64,
    created_at: i64,
    sent_at: i64,
    message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    direction: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sender_id: Option<String>,
}

impl StagedReply {
    pub fn capture(conn: &rusqlite::Connection, scope: &Scope, row: i64, id: &str, scheduled: bool)
        -> ch_db::Result<Option<Self>> {
        let Some(chat) = ch_db::get_conversation(conn, &scope.account, &scope.chat)? else {
            return Ok(None);
        };
        Ok(ch_db::get_message_by_id(conn, row)?.filter(|m| {
            !chat.is_gone && m.conversation_id == chat.id && m.message_id == id
                && m.topic_id == scope.topic && m.deleted_at.is_none() && !m.is_scheduled
                && m.action.is_none() && matches!(m.direction.as_str(), "in" | "out")
                && !m.delivery.as_deref().is_some_and(|v| matches!(v, "pending" | "failed") || scheduled && v == "sending")
                && ch_protocol::common::is_valid_id(id) && !id.starts_with("local:")
        }).map(|m| Self { row_id: m.id, created_at: m.created_at, sent_at: m.sent_at, message_id: m.message_id,
            direction: scheduled.then_some(m.direction), sender_id: scheduled.then_some(m.sender_id).flatten() }))
    }

    pub(crate) fn target(&self) -> ch_protocol::methods::ReplyTarget {
        ch_protocol::methods::ReplyTarget { message_id: self.message_id.clone(), ..Default::default() }
    }

    pub(crate) fn matches(&self, conn: &rusqlite::Connection, scope: &Scope) -> ch_db::Result<bool> {
        Ok(Self::capture(conn, scope, self.row_id, &self.message_id, self.direction.is_some())?.as_ref() == Some(self))
    }

    fn bounded(&self) -> bool {
        self.row_id > 0 && ch_protocol::common::is_valid_id(&self.message_id)
            && !self.message_id.starts_with("local:")
            && self.direction.as_deref().is_none_or(|direction| matches!(direction, "in" | "out"))
            && self.sender_id.as_deref().is_none_or(ch_protocol::common::is_valid_id)
    }

    pub(crate) fn scheduled(&self) -> bool { self.direction.is_some() }
}
impl Intent {
    pub fn check(&self) -> Result<()> {
        if self.caption.len() > 4096 || self.caption.chars().count() > 1024
            || self.reply.as_ref().is_some_and(|reply| !reply.bounded()
                || reply.scheduled() != self.schedule_at.is_some())
            || self.schedule_at.is_some_and(|date| self.silent || !crate::outbox::valid_text_schedule(date, 0)) {
            Err(Error::Integrity)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoOperation { Set, Replace }
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoIntent { pub attempt_id: String, pub operation: PhotoOperation }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhotoPurpose { #[serde(rename="group_photo")] GroupPhoto }
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoImage { pub format: String, pub width: u32, pub height: u32 }

#[derive(Clone, PartialEq, Eq)]
pub enum Phase { Ready, Claimed(Intent), Consumed(Intent), PhotoClaimed(PhotoIntent), PhotoConsumed(PhotoIntent), Discarded }
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum PhaseIntent { File(Intent), Photo(PhotoIntent) }
#[derive(Serialize, Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
enum PhaseWire { Ready, Claimed(PhaseIntent), Consumed(PhaseIntent), Discarded }
impl Serialize for Phase {
    fn serialize<S:serde::Serializer>(&self,s:S)->std::result::Result<S::Ok,S::Error> {
        let wire=match self {
            Self::Ready=>PhaseWire::Ready, Self::Discarded=>PhaseWire::Discarded,
            Self::Claimed(v)=>PhaseWire::Claimed(PhaseIntent::File(v.clone())),
            Self::Consumed(v)=>PhaseWire::Consumed(PhaseIntent::File(v.clone())),
            Self::PhotoClaimed(v)=>PhaseWire::Claimed(PhaseIntent::Photo(v.clone())),
            Self::PhotoConsumed(v)=>PhaseWire::Consumed(PhaseIntent::Photo(v.clone())),
        }; wire.serialize(s)
    }
}
impl<'de> Deserialize<'de> for Phase {
    fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
        Ok(match PhaseWire::deserialize(d)? {
            PhaseWire::Ready=>Self::Ready, PhaseWire::Discarded=>Self::Discarded,
            PhaseWire::Claimed(PhaseIntent::File(v))=>Self::Claimed(v),
            PhaseWire::Consumed(PhaseIntent::File(v))=>Self::Consumed(v),
            PhaseWire::Claimed(PhaseIntent::Photo(v))=>Self::PhotoClaimed(v),
            PhaseWire::Consumed(PhaseIntent::Photo(v))=>Self::PhotoConsumed(v),
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jpeg,
    Png,
    Mp4,
    Other,
}
impl Format {
    pub(super) const PREFIX_BYTES: usize = 16;

    pub fn detect(prefix: &[u8], mp4_video: bool) -> Self {
        if prefix.starts_with(b"\xff\xd8\xff") {
            Self::Jpeg
        } else if prefix.starts_with(b"\x89PNG\r\n\x1a\n") {
            Self::Png
        } else if mp4_video
            && matches!(prefix, [a, b, c, d, b'f', b't', b'y', b'p', _, _, _, _, _, _, _, _, ..]
                if u32::from_be_bytes([*a, *b, *c, *d]) >= 16)
            && matches!(prefix.get(8..12), Some(b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1" | b"MSNV"))
        {
            Self::Mp4
        } else {
            Self::Other
        }
    }

    /// Wire kind derived solely from the original staged format and reviewed options.
    pub fn file_kind(self, as_file: bool) -> ch_protocol::methods::FileKind {
        use ch_protocol::methods::FileKind;
        match (self, as_file) {
            (Self::Jpeg | Self::Png, false) => FileKind::Photo,
            (Self::Mp4, false) => FileKind::Video,
            _ => FileKind::Document,
        }
    }
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fingerprint {
    pub dev: u64,
    pub ino: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    links: u64,
    pub size: u64,
    mtime: i64,
    mtime_nsec: i64,
    ctime: i64,
    ctime_nsec: i64,
}
impl From<Metadata> for Fingerprint {
    fn from(m: Metadata) -> Self {
        Self {
            dev: m.dev(),
            ino: m.ino(),
            mode: m.mode(),
            uid: m.uid(),
            gid: m.gid(),
            links: m.nlink(),
            size: m.len(),
            mtime: m.mtime(),
            mtime_nsec: m.mtime_nsec(),
            ctime: m.ctime(),
            ctime_nsec: m.ctime_nsec(),
        }
    }
}
impl Fingerprint {
    pub(super) fn same_unlinked_contents(&self, original:&Self)->bool {
        self.dev==original.dev && self.ino==original.ino && self.mode==original.mode
            && self.uid==original.uid && self.gid==original.gid && self.links==0
            && self.size==original.size && self.mtime==original.mtime && self.mtime_nsec==original.mtime_nsec
    }
    pub fn staged(&self) -> bool {
        self.mode == libc::S_IFREG | 0o400
            && self.uid == uid()
            && self.links == 1
            && self.ino != 0
            && (0..1_000_000_000).contains(&self.mtime_nsec)
            && (0..1_000_000_000).contains(&self.ctime_nsec)
    }
}
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u8,
    pub stage_id: String,
    pub client_id: String,
    pub scope: Scope,
    pub created: i64,
    pub name: String,
    pub size: u64,
    pub format: Format,
    pub fingerprint: Fingerprint,
    pub sha256: String,
    pub phase: Phase,
    #[serde(skip_serializing_if="Option::is_none")]
    pub purpose: Option<PhotoPurpose>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub image: Option<PhotoImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_duration: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_note_duration: Option<u64>,
}
// Distinct strict wire structs preserve v1 decoding while keeping every v2 field
// required and every photo literal a STRING (serde unit enums also accept maps).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileManifestWire {
    version:u8,stage_id:String,client_id:String,scope:Scope,created:i64,name:String,size:u64,
    format:Format,fingerprint:Fingerprint,sha256:String,phase:Phase,
    voice_duration:Option<u64>,
    video_note_duration:Option<u64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoManifestWire {
    version:u8,stage_id:String,client_id:String,scope:Scope,created:i64,name:String,size:u64,
    format:String,fingerprint:Fingerprint,sha256:String,phase:PhotoPhaseWire,purpose:String,image:PhotoImage,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoIntentWire { attempt_id:String, operation:String }
#[derive(Deserialize)]
#[serde(rename_all="lowercase",deny_unknown_fields)]
enum PhotoClaimWire { Claimed(PhotoIntentWire), Consumed(PhotoIntentWire) }
#[derive(Deserialize)]
#[serde(untagged)]
enum PhotoPhaseWire { Unit(String), Claim(PhotoClaimWire) }
impl PhotoPhaseWire {
    fn phase(self)->std::result::Result<Phase,&'static str> {
        let (intent,consumed)=match self {
            Self::Unit(unit)=>return match unit.as_str() {"ready"=>Ok(Phase::Ready),"discarded"=>Ok(Phase::Discarded),_=>Err("invalid photo phase")},
            Self::Claim(PhotoClaimWire::Claimed(intent))=>(intent,false),
            Self::Claim(PhotoClaimWire::Consumed(intent))=>(intent,true),
        };
        let operation=match intent.operation.as_str() {"set"=>PhotoOperation::Set,"replace"=>PhotoOperation::Replace,_=>return Err("invalid photo operation")};
        let intent=PhotoIntent {attempt_id:intent.attempt_id,operation};
        Ok(if consumed {Phase::PhotoConsumed(intent)} else {Phase::PhotoClaimed(intent)})
    }
}
impl<'de> Deserialize<'de> for Manifest {
    fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire { File(FileManifestWire), Photo(PhotoManifestWire) }
        let result=match Wire::deserialize(d)? {
            Wire::File(v)=>Self {version:v.version,stage_id:v.stage_id,client_id:v.client_id,scope:v.scope,
                created:v.created,name:v.name,size:v.size,format:v.format,fingerprint:v.fingerprint,
                sha256:v.sha256,phase:v.phase,purpose:None,image:None,voice_duration:v.voice_duration,video_note_duration:v.video_note_duration},
            Wire::Photo(v)=>{
                if v.version!=2 || v.purpose!="group_photo" || v.format!="png" {return Err(serde::de::Error::custom("invalid photo purpose/version/format"));}
                Self {version:2,stage_id:v.stage_id,client_id:v.client_id,scope:v.scope,created:v.created,
                    name:v.name,size:v.size,format:Format::Png,fingerprint:v.fingerprint,sha256:v.sha256,
                    phase:v.phase.phase().map_err(serde::de::Error::custom)?,purpose:Some(PhotoPurpose::GroupPhoto),image:Some(v.image),voice_duration:None,video_note_duration:None}
            },
        };
        result.check().map_err(|_|serde::de::Error::custom("invalid managed manifest"))?;Ok(result)
    }
}
pub fn hex(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn opaque(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256
}
pub fn sanitize(name: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(s) = name {
        for c in s.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
            if out.len() + c.len_utf8() > 255 { break; }
            out.push(c);
        }
    }
    if out.trim().is_empty() || out == "." || out == ".." {
        "attachment".into()
    } else {
        out
    }
}
impl Manifest {
    pub fn recording_kind(&self) -> Option<RecordingKind> {
        match (self.voice_duration, self.video_note_duration) {
            (Some(_), None) => Some(RecordingKind::Voice),
            (None, Some(_)) => Some(RecordingKind::VideoNote),
            _ => None,
        }
    }

    pub(super) fn recording_duration(&self) -> Option<u64> {
        self.voice_duration.or(self.video_note_duration)
    }

    pub(crate) fn reply(&self) -> Option<&StagedReply> {
        match &self.phase {
            Phase::Claimed(intent) | Phase::Consumed(intent) => intent.reply.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn check_reply(&self, conn: &rusqlite::Connection) -> ch_db::Result<bool> {
        let (Phase::Claimed(intent) | Phase::Consumed(intent)) = &self.phase else { return Ok(false); };
        intent.reply.as_ref().map_or(Ok(true), |reply| reply.matches(conn, &self.scope))
    }

    pub fn is_group_photo(&self)->bool { self.version==2 && self.purpose==Some(PhotoPurpose::GroupPhoto) }
    pub fn photo_source(&self)->Result<ch_protocol::group_photo::GroupPhotoSource> {
        self.check()?;
        let image=self.image.as_ref().filter(|_|self.is_group_photo()).ok_or(Error::Integrity)?;
        Ok(ch_protocol::group_photo::GroupPhotoSource {size:self.size as i64,sha256:self.sha256.clone(),
            format:image.format.clone(),width:image.width as i64,height:image.height as i64})
    }

    pub(super) fn check_intent(&self, intent: &Intent) -> Result<()> {
        intent.check()?;
        if self.recording_kind().is_some() {
            if !intent.caption.is_empty() || intent.as_file || intent.spoiler || intent.silent
                || intent.schedule_at.is_some()
            {
                return Err(Error::Integrity);
            }
        } else if intent.reply.is_some() && intent.schedule_at.is_none()
            || intent.schedule_at.is_some() && self.scope.plugin != "telegram" {
            return Err(Error::Integrity);
        }
        Ok(())
    }

    pub fn check(&self) -> Result<()> {
        if !matches!(self.version,1|2)
            || !hex(&self.stage_id, 32)
            || !hex(&self.client_id, 32)
            || self.client_id == self.stage_id
            || !opaque(&self.scope.account)
            || !opaque(&self.scope.plugin)
            || !opaque(&self.scope.chat)
            || self.scope.topic.as_ref().is_some_and(|s| !opaque(s))
            || self.scope.account_created < 0
            || self.created < 0
            || self.size == 0
            || self.size > MAX_BYTES
            || self.size != self.fingerprint.size
            || !self.fingerprint.staged()
            || self.name != sanitize(Some(&self.name))
            || !hex(&self.sha256, 64)
        {
            return Err(Error::Integrity);
        }
        match (self.version,self.purpose,self.image.as_ref()) {
            (1,None,None) if !matches!(self.phase,Phase::PhotoClaimed(_)|Phase::PhotoConsumed(_))=>{},
            (2,Some(PhotoPurpose::GroupPhoto),Some(image)) => {
                if self.scope.topic.is_some() || self.size>1_048_576 || self.format!=Format::Png
                    || image.format!="png_rgb8_square_v1" || !(160..=1024).contains(&image.width)
                    || image.width!=image.height || matches!(self.phase,Phase::Claimed(_)|Phase::Consumed(_)) {
                    return Err(Error::Integrity);
                }
                if let Phase::PhotoClaimed(intent)|Phase::PhotoConsumed(intent)=&self.phase
                    && (!hex(&intent.attempt_id,32) || intent.attempt_id==self.stage_id || intent.attempt_id==self.client_id) {
                    return Err(Error::Integrity);
                }
            },
            _=>return Err(Error::Integrity),
        }
        if let Some(duration) = self.recording_duration() {
            let kind = self.recording_kind().ok_or(Error::Integrity)?;
            if self.version != 1 || self.size > kind.max_bytes() || self.format != Format::Other
                || !(1..=kind.max_seconds()).contains(&duration)
            {
                return Err(Error::Integrity);
            }
        }
        if let Phase::Claimed(intent) | Phase::Consumed(intent) = &self.phase {
            self.check_intent(intent)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v1_phase_and_nullable_topic_wire_shape_is_unchanged() {
        let intent = Intent { caption: " literal ".into(), as_file: true, spoiler: false, silent: false, schedule_at: None, reply: None };
        assert_eq!(serde_json::to_value(Phase::Ready).unwrap(), json!("ready"));
        assert_eq!(serde_json::to_value(Phase::Claimed(intent.clone())).unwrap(),
            json!({"claimed":{"caption":" literal ","as_file":true,"spoiler":false}}));
        assert_eq!(serde_json::to_value(Phase::Consumed(intent)).unwrap(),
            json!({"consumed":{"caption":" literal ","as_file":true,"spoiler":false}}));
        assert_eq!(serde_json::to_value(Phase::Discarded).unwrap(), json!("discarded"));
        let mut value = json!({"account":"a","plugin":"p","account_created":1,"chat":"c","topic":null});
        let scope: Scope = serde_json::from_value(value.clone()).unwrap();
        assert!(scope.topic.is_none());
        value.as_object_mut().unwrap().remove("topic");
        assert!(serde_json::from_value::<Scope>(value).is_err());
    }

    #[test]
    fn duplicate_and_unknown_manifest_fields_remain_rejected() {
        assert!(serde_json::from_str::<Scope>(
            r#"{"account":"a","account":"b","plugin":"p","account_created":1,"chat":"c","topic":null}"#
        ).is_err());
        assert!(serde_json::from_value::<Intent>(json!({
            "caption":"", "as_file":false, "spoiler":false, "released":true
        })).is_err());
        assert!(serde_json::from_value::<Phase>(json!("released")).is_err());
    }
}
