use ch_core::{
    history::ChatKey,
    history::HistoryError,
    host::{HostError, PluginState},
    outbox::OutboxError,
    runtime::RuntimeError,
};
use ch_protocol::{
    ErrorCode,
    dto::{Entity, EntityType, FolderIncludeKind},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub type Object = Map<String, Value>;
pub(crate) type Result<T> = std::result::Result<T, Failure>;

// For opt-in literals, default is only applied when the member is absent.
fn schedule_date<'de, D: serde::Deserializer<'de>>(deserializer: D)
    -> std::result::Result<Option<ch_protocol::common::Timestamp>, D::Error> {
    let value = String::deserialize(deserializer)?;
    let bad = || serde::de::Error::custom("invalid schedule date");
    let ms = value.parse::<i64>().map_err(|_| bad())?;
    if ms <= 0 || ms.to_string() != value || ms % 1_000 != 0 {
        return Err(bad());
    }
    ch_protocol::common::Timestamp::from_unix_millis(ms).map(Some).ok_or_else(bad)
}
fn present_file_reply<'de, D: serde::Deserializer<'de>>(deserializer: D)
    -> std::result::Result<Option<crate::replies::Selection>, D::Error> {
    crate::replies::Selection::deserialize(deserializer).map(Some)
}
pub(crate) fn only_true<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<bool, D::Error> {
    if bool::deserialize(deserializer)? {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("expected true"))
    }
}

const MAX_FORWARD_MESSAGES: usize = 16;

fn forward_additional_sources<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<ForwardSource>, D::Error> {
    let sources = Vec::deserialize(deserializer)?;
    if (1..MAX_FORWARD_MESSAGES).contains(&sources.len()) {
        Ok(sources)
    } else {
        Err(serde::de::Error::custom("expected 1 to 15 additional forward sources"))
    }
}

fn forward_message_count<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<u8>, D::Error> {
    let count = u8::deserialize(deserializer)?;
    if (2..=MAX_FORWARD_MESSAGES).contains(&usize::from(count)) {
        Ok(Some(count))
    } else {
        Err(serde::de::Error::custom("expected 2 to 16 forward messages"))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Failure {
    Locked,
    Invalid,
    Missing,
    Unsupported,
    Conflict,
    Unavailable,
    StorageUnavailable,
    Internal,
    OutcomeUnknown,
    GroupJoinUnknown,
    GroupJoinNotDispatched,
    GroupJoinRejected,
    GroupCreateUnknown,
    GroupCreateNotDispatched,
    GroupCreateRejected,
    PhotoBeforeRemote,
    PhotoUploadOnly,
}

impl Failure {
    pub(crate) fn reply(self) -> Value {
        let (code, message) = match self {
            Self::Locked => ("unavailable", "Application is locked."),
            Self::GroupJoinUnknown => ("unavailable", "Joining may have occurred or a request may have been sent. This action is not retried."),
            Self::GroupJoinNotDispatched | Self::GroupJoinRejected => ("unavailable", "This action did not join the group."),
            Self::GroupCreateUnknown => ("unavailable", "A group may have been created. This action is not retried."),
            Self::GroupCreateNotDispatched | Self::GroupCreateRejected => ("unavailable", "The group was not created."),
            Self::Invalid => ("invalid_request", "Invalid request or cursor."),
            Self::Missing => ("not_found", "The requested item was not found."),
            Self::Unsupported => (
                "unsupported",
                "This feature is unavailable for this account.",
            ),
            Self::Conflict => ("conflict", "The item changed. Reload its current state."),
            Self::Unavailable => ("unavailable", "The service is currently unavailable."),
            Self::StorageUnavailable => ("unavailable", "The service is unavailable after a storage error."),
            Self::Internal => ("internal", "The operation could not be completed."),
            Self::PhotoBeforeRemote | Self::PhotoUploadOnly => ("unavailable", "The upload stopped before changing the group photo."),
            Self::OutcomeUnknown => ("unavailable", "The action may have completed. Reload before trying again."),
        };
        let mut reply = json!({"ok":false,"error":{"code":code,"message":message}});
        if matches!(self,Self::Locked) {reply["error"]["reason"]=json!("appLocked");}
        if matches!(self,Self::StorageUnavailable) {reply["error"]["reason"]=json!("storageUnavailable");}
        if matches!(self, Self::OutcomeUnknown | Self::GroupCreateUnknown | Self::GroupJoinUnknown) {
            reply["error"]["outcomeUnknown"] = json!(true);
            reply["error"]["retrySafe"] = json!(false);
        }
        if matches!(self, Self::GroupJoinNotDispatched | Self::GroupJoinRejected) {
            reply["error"]["retrySafe"]=json!(false);
            reply["error"]["groupJoin"]=json!({"version":1,"outcome":"not_performed","basis":if matches!(self,Self::GroupJoinRejected) {"telegram_rejected"} else {"not_dispatched"},"retrySafe":false});
        }
        if matches!(self, Self::GroupCreateNotDispatched | Self::GroupCreateRejected) {
            reply["error"]["retrySafe"]=json!(false);
            reply["error"]["groupCreate"]=json!({"version":1,"outcome":"not_created","basis":if matches!(self,Self::GroupCreateRejected) {"telegram_rejected"} else {"not_dispatched"},"retrySafe":false});
        }
        if matches!(self,Self::PhotoBeforeRemote|Self::PhotoUploadOnly) {
            reply["error"]["retrySafe"]=json!(false);
            reply["error"]["groupPhotoUpload"]=json!({"version":1,"phase":if matches!(self,Self::PhotoUploadOnly) {"upload_only"}else{"before_remote"},"finalDispatched":false,"retrySafe":false});
        }
        reply
    }
}

impl From<&HostError> for Failure {
    fn from(e: &HostError) -> Self {
        match e {
            HostError::UnknownAccount(_) | HostError::UnknownPlugin(_) => Self::Missing,
            HostError::AccountBusy(..)
            | HostError::AccountAlreadyStarted(_)
            | HostError::SingleAccount(_) => Self::Conflict,
            HostError::Rpc(err) | HostError::PhotoSettled(err) => match err.code() {
                ErrorCode::InvalidParams | ErrorCode::InvalidRequest => Self::Invalid,
                ErrorCode::NotFound | ErrorCode::UnknownAccount => Self::Missing,
                ErrorCode::MethodNotFound | ErrorCode::NotSupported => Self::Unsupported,
                ErrorCode::AuthRequired | ErrorCode::Forbidden | ErrorCode::Cancelled => {
                    Self::Conflict
                }
                ErrorCode::Internal | ErrorCode::Unknown(_) => Self::Internal,
                _ => Self::Unavailable,
            },
            HostError::Json(_) | HostError::InvalidMethod(..) => Self::Internal,
            _ => Self::Unavailable,
        }
    }
}
impl From<RuntimeError> for Failure {
    fn from(e: RuntimeError) -> Self {
        match e {
            RuntimeError::UnknownAccount(_) | RuntimeError::UnknownPlugin(_) => Self::Missing,
            RuntimeError::InvalidSettings(_) => Self::Invalid,
            RuntimeError::AccountExists(_) | RuntimeError::SourceInUse => Self::Conflict,
            RuntimeError::PluginUnavailable { .. } | RuntimeError::Secret(_) => Self::Unavailable,
            RuntimeError::Host(e) => Self::from(&e),
            _ => Self::Internal,
        }
    }
}
impl From<HistoryError> for Failure {
    fn from(e: HistoryError) -> Self {
        match e {
            HistoryError::UnknownAccount(_) => Self::Missing,
            HistoryError::UnknownMessage(_) => Self::Invalid,
            HistoryError::Plugin(e) => Self::from(e.as_ref()),
            HistoryError::Storage(_) => Self::Internal,
            _ => Self::Unavailable,
        }
    }
}
impl From<OutboxError> for Failure {
    fn from(e: OutboxError) -> Self {
        match e {
            OutboxError::InvalidRequest(_) => Self::Invalid,
            OutboxError::NotFound(_) | OutboxError::UnknownAccount(_) => Self::Missing,
            OutboxError::WrongState { .. } | OutboxError::AdmissionConflict => Self::Conflict,
            OutboxError::Stopped | OutboxError::ManagedUnavailable => Self::Unavailable,
            _ => Self::Internal,
        }
    }
}
impl From<ch_db::Error> for Failure {
    fn from(_: ch_db::Error) -> Self {
        Self::Internal
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Thread {
    pub account_id: String,
    pub chat_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub topic_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ForwardSource {
    pub thread: Thread,
    pub selection: crate::replies::Selection,
}

impl Thread {
    pub fn chat_key(&self) -> ChatKey {
        ChatKey {
            account_id: self.account_id.clone(),
            chat_id: self.chat_id.clone(),
            topic_id: self.topic_id.clone(),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Window {
    Latest,
    Refresh,
    Older { before: Option<String> },
    Newer { after: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Span {
    #[serde(rename = "type")]
    kind: EntityType,
    offset: u64,
    length: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_emoji_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collapsed: Option<bool>,
}

impl From<Span> for Entity {
    fn from(e: Span) -> Self {
        Self {
            kind: e.kind,
            offset: e.offset,
            length: e.length,
            url: e.url,
            user_id: e.user_id,
            language: e.language,
            custom_emoji_id: e.custom_emoji_id,
            collapsed: e.collapsed,
        }
    }
}
impl From<Entity> for Span {
    fn from(e: Entity) -> Self {
        Self {
            kind: e.kind,
            offset: e.offset,
            length: e.length,
            url: e.url,
            user_id: e.user_id,
            language: e.language,
            custom_emoji_id: e.custom_emoji_id,
            collapsed: e.collapsed,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct MaxFolderRules {
    pub(crate) include_kinds: Vec<FolderIncludeKind>,
    pub(crate) exclude_muted: bool,
    pub(crate) exclude_read: bool,
}
impl MaxFolderRules {
    pub(crate) fn valid(&self)->bool {
        const KINDS:[&str;5]=["contacts","non_contacts","groups","channels","bots"];
        self.include_kinds.iter().map(FolderIncludeKind::as_str)
            .eq(KINDS.into_iter().filter(|kind|self.include_kinds.iter().any(|entry|entry.as_str()==*kind)))
    }
}

pub(crate) enum FileImportPurpose { Voice, VideoNote }

fn present_file_import_purpose<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<FileImportPurpose>, D::Error> {
    // Enum unit variants also support a map with null by default; only the wire
    // literal can opt into a dedicated voice selection.
    match String::deserialize(d)?.as_str() {
        "voice" => Ok(Some(FileImportPurpose::Voice)),
        "video_note" => Ok(Some(FileImportPurpose::VideoNote)),
        _ => Err(serde::de::Error::custom("invalid file import purpose")),
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Request {
    ReviewFolderRules {account_id:String,folder_id:String},
    DiscardFolderRules {account_id:String,context:String},
    SetChatFolderRules {account_id:String,context:String,changes:crate::chat_flags::folder_rules::Changes},
    FolderRulesStatus {attempt:String},
    ReviewAccountSignOut {account_id:String},
    DiscardAccountSignOut {account_id:String,context:String},
    SignOutAccount {account_id:String,context:String},
    AccountSignOutStatus {attempt:String},
    ReviewPinnedOrder {account_id:String},
    DiscardPinnedOrder {account_id:String,context:String},
    ReorderPinnedChats {account_id:String,context:String,item_ids:Vec<String>},
    PinnedOrderStatus {attempt:String},
    ReviewChatLeave {thread:Thread},
    DiscardChatLeave {thread:Thread,context:String},
    LeaveChat {thread:Thread,context:String},
    ChatLeaveStatus {attempt:String},
    ReadOwnProfileEdit {account_id:String},
    ReviewOwnProfileUpdate {account_id:String,context:String,change:crate::pinned::OwnProfileChange},
    UpdateOwnProfile {account_id:String,context:String},
    OwnProfileUpdateStatus {attempt:String},
    DiscardOwnProfileUpdate {account_id:String,context:String},
    ReviewClearHistory {thread:Thread},
    ClearHistory {thread:Thread,context:String},
    ClearHistoryStatus {attempt:String},
    Inventory {},
    GetAppPreferences {},
    #[cfg(target_os = "linux")]
    GetDownloadDestination {},
    #[cfg(target_os = "linux")]
    ChooseDownloadFolder {},
    #[cfg(target_os = "linux")]
    ClearDownloadFolder {},
    #[cfg(target_os = "linux")]
    SetAskDownloadPath { enabled: bool },
    GetLocalActivity {thread:Thread},
    ClearLocalActivity {thread:Thread,user_id:String,incarnation:String},
    #[cfg(target_os = "linux")]
    GetCacheUsage {},
    #[cfg(target_os = "linux")]
    ClearMediaCache { category: crate::cache_storage::Category },
    ListRelationshipCategories {},
    SaveRelationshipCategories {categories:Vec<crate::relationship::CategoryEdit>,revision:String},
    ListPersonCategories {account_id:String,user_id:Option<String>,chat_id:Option<String>},
    SetPersonCategories {account_id:String,user_id:Option<String>,chat_id:Option<String>,category_ids:Vec<String>,expected_category_ids:Vec<String>,expected_target_revision:String},
    ListRelationshipChats {account_id:String,archived:Option<bool>,category_id:String},
    GetGhostMode {},
    SetGhostMode {enabled:bool},
    SaveAppPreferences {expected_revision:String,preferences:crate::preferences::Preferences},
    ReadFolderManagement {account_id:String,query:String},
    CreateChatFolder {account_id:String,context:String,title:String,chat_choice_ids:Vec<String>},
    RenameChatFolder {account_id:String,folder_id:String,context:String,title:String},
    DeleteChatFolder {account_id:String,folder_id:String,context:String},
    SetChatFolderChats {account_id:String,folder_id:String,context:String,add_choice_ids:Vec<String>,remove_member_ids:Vec<String>},
    SetMaxChatFolderRules {account_id:String,folder_id:String,context:String,rules:MaxFolderRules},
    ListChatFolders {account_id:String},
    ListLocalFolders {},
    SaveLocalFolders { revision: String, folders: Vec<crate::local_folders::Edit> },
    ListLocalFolderChats {
        folder_id: String,
        query: String,
        #[serde(deserialize_with = "Option::deserialize")]
        cursor: Option<String>,
    },
    GetLocalFolderMembership { thread: Thread },
    SetLocalFolderMembership { thread: Thread, folder_id: String, revision: String, member: bool },
    RefreshChatFolders {account_id:String,context:String},
    ListFolderChats {account_id:String,folder_id:String,context:String,query:String},
    ListChats {
        account_id: String,
        archived: Option<bool>,
    },
    History {
        thread: Thread,
        window: Window,
        limit: u32,
    },
    MarkConversationRead { thread: Thread, selection: crate::replies::Selection },
    ListUnreadAttention { thread: Thread, kind: ch_core::runtime::AttentionKind },
    OpenUnreadAttention { thread: Thread, kind: ch_core::runtime::AttentionKind, review_id: String, message_id: String, limit: u32 },
    MarkUnreadAttentionRead { thread: Thread, kind: ch_core::runtime::AttentionKind, review_id: String, message_ids: Vec<String> },
    SampleHistoryBefore { thread: Thread, before_at: ch_protocol::Timestamp },
    OpenCachedMessage {thread:Thread,message_id:String,limit:u32,context:Option<String>},
    OpenServicePin {thread:Thread,selection:crate::replies::Selection,history_generation:String,target_message_id:String,limit:u32},
    OpenCachedMedia {
        thread: Thread,
        selection: crate::replies::Selection,
        attachment_id: Option<String>,
        gallery_fingerprint: Option<String>,
    },
    OpenChatAvatar {thread:Thread},
    OpenChatThumbnail {thread:Thread,thumbnail:crate::projection::ChatThumbnail},
    CloseCachedMedia {session_id:String},
    FillGap {
        thread: Thread,
        gap_id: String,
    },
    GetComposerDraft { thread: Thread },
    SaveComposerDraft { thread: Thread, expected_revision: String, edit: crate::composer_drafts::DraftEdit },
    SyncComposerDraft { thread: Thread, expected_revision: String },
    EnqueueText {
        thread: Thread,
        text: String,
        #[serde(default)]
        entities: Vec<Span>,
        #[serde(default)]
        reply_to: Option<crate::replies::Selection>,
        #[serde(default, deserialize_with = "only_true")]
        silent: bool,
        #[serde(default, deserialize_with = "schedule_date")]
        schedule_at: Option<ch_protocol::common::Timestamp>,
    },
    SearchMedia {thread:Thread,kind:ch_protocol::methods::MediaSearchKind,
        #[serde(deserialize_with="Option::deserialize")] query:Option<String>,limit:u32,
        #[serde(deserialize_with="Option::deserialize")] cursor:Option<String>},
    ListChatTopics {thread:Thread,source:crate::pinned::TopicSource,limit:u32,
        #[serde(deserialize_with="Option::deserialize")] cursor:Option<String>},
    GetChatTopic {thread:Thread},
    ListScheduledMessages {thread:Thread},
    EditScheduledMessage {thread:Thread,selection:crate::pinned::ScheduledSelection,
        #[serde(deserialize_with="Option::deserialize")] text:Option<String>,
        #[serde(deserialize_with="Option::deserialize")] schedule_at:Option<String>},
    DeleteScheduledMessage {thread:Thread,selection:crate::pinned::ScheduledSelection},
    SendScheduledMessageNow {thread:Thread,selection:crate::pinned::ScheduledSelection},
    CreateChatTopic {thread:Thread,title:String,icon_color:u32,action_context:String},
    EditChatTopic {thread:Thread,patch:crate::pinned::TopicPatch,action_context:String},
    PinChatTopic {thread:Thread,pinned:bool,action_context:String},
    ListChatMembers {thread:Thread,filter:ch_protocol::methods::MemberFilter,limit:u32,
        #[serde(deserialize_with="Option::deserialize")] cursor:Option<String>},
    ListCommonChats {account_id:String,user_context:String,limit:u32},
    ListProfileStories {account_id:String,user_context:String},
    OpenProfileStory {account_id:String,user_context:String,story_id:String},
    ListBlockedUsers {account_id:String,limit:u32,#[serde(deserialize_with="Option::deserialize")] cursor:Option<String>},
    SetUserBlocked {account_id:String,user_id:String,user_context:String,blocked:bool},
    OpenStickerClip {account_id:String,sticker_id:String,clip_context:String},
    ListSavedGifs {account_id:String},
    ListThreadGifs {thread:Thread},
    SearchGifs {account_id:String,query:String,cursor:Option<String>,thread:Option<Thread>},
    SendGif {thread:Thread,context:String,gif_id:String},
    ListEmojiPacks {account_id:String},
    OpenEmojiPack {account_id:String,context:String,pack_id:String},
    OpenEmojiMedia {account_id:String,source:crate::pinned::EmojiMediaSource},
    OpenSavedGif {account_id:String,context:String,gif_id:String,mode:crate::pinned::SavedGifMode},
    OpenProfilePhoto {account_id:String,photo_context:String},
    OpenStickerThumbnail {account_id:String,sticker_id:String,preview_context:String},
    ListStickerChoices {account_id:String,source:crate::pinned::StickerSource,#[serde(default,deserialize_with="sticker_send_target")] send_target:Option<crate::pinned::StickerSendTarget>},
    ListInstalledStickerPacks {account_id:String},
    SearchStickerPacks {account_id:String,query:String},
    GetStickerChoicePack {account_id:String,sticker_id:String,choice_pack_context:String,#[serde(default,deserialize_with="sticker_send_target")] send_target:Option<crate::pinned::StickerSendTarget>},
    SetStickerPackInstalled {account_id:String,pack_id:String,management_context:String,installed:bool},
    GetStickerPackChoices {account_id:String,pack_id:String,pack_context:String,#[serde(default,deserialize_with="sticker_send_target")] send_target:Option<crate::pinned::StickerSendTarget>},
    ListStickerSendReceipts {account_id:String,limit:u32,#[serde(deserialize_with="Option::deserialize")] cursor:Option<String>},
    EnqueueSticker(crate::pinned::StickerSendIntent),
    GetStickerAdmission(crate::pinned::StickerSendIntent),
    SetStickerFavorite {account_id:String,sticker_id:String,action_context:String,favorite:bool},
    ListAccountSessions {account_id:String},
    GetAccountPrivacy {account_id:String},
    SetAccountPrivacy {account_id:String,key:String,value:ch_protocol::dto::PrivacyValue},
    GetAccountTwoFactor {account_id:String},
    SetAccountTwoFactor {account_id:String,current_password:Option<String>,new_password:Option<String>,hint:Option<String>,email:Option<String>},
    TerminateAccountSessions {account_id:String,session_context:String,#[serde(deserialize_with="Option::deserialize")] session_id:Option<String>},
    LookupUsername {account_id:String,username:String},
    LookupPhone {account_id:String,phone:String},
    SetContact {account_id:String,user_id:String,contact_context:String,change:crate::pinned::ContactChange},
    ReviewMessageForward {
        thread: Thread,
        selection: crate::replies::Selection,
        query: String,
        #[serde(default, deserialize_with = "forward_additional_sources")]
        additional_sources: Vec<ForwardSource>,
    },
    ForwardMessage {thread:Thread,context:String,target_chat_id:String},
    ForwardMessageToChats {
        thread: Thread,
        context: String,
        target_chat_ids: Vec<String>,
        #[serde(default, deserialize_with = "only_true")]
        drop_author: bool,
        #[serde(default, deserialize_with = "forward_message_count")]
        message_count: Option<u8>,
    },
    ListMessageReaders {thread:Thread,selection:crate::replies::Selection},
    ListMessageEditHistory {thread:Thread,selection:crate::replies::Selection,before:Option<String>},
    TranslateMessage {thread:Thread,selection:crate::replies::Selection,to_language:String},
    TranscribeMessage {thread:Thread,selection:crate::replies::Selection},
    PressBotButton {thread:Thread,selection:crate::replies::Selection,button:crate::pinned::BotButtonSelection},
    ListBotCommands {source:crate::pinned::BotCommandSource},
    ListMessageReplies {thread:Thread,selection:crate::replies::Selection,limit:u32,#[serde(deserialize_with="Option::deserialize")] cursor:Option<String>},
    SendChannelComment {thread:Thread,selection:crate::replies::Selection,context:String,text:String,#[serde(default)] entities:Vec<Span>},
    GetOwnProfile {account_id:String},
    GetSenderProfile {thread:Thread,selection:crate::replies::Selection},
    GetMentionProfile {thread:Thread,selection:crate::replies::Selection,mention:crate::pinned::MentionSelection},
    ListPinnedMessages {thread:Thread,limit:u32,cursor:Option<String>},
    EditText {
        thread: Thread,
        message_id: String,
        text: String,
        entities: Vec<Span>,
        #[serde(default)]
        caption: bool,
    },
    DeleteMessages { thread: Thread, message_ids: Vec<String>, revoke: bool },
    PinMessage { thread: Thread, message_id: String, silent: bool },
    UnpinMessage { thread: Thread, message_id: String },
    ReadGroupJoinRequests {thread:Thread,limit:u32,#[serde(deserialize_with="Option::deserialize")] cursor:Option<String>},
    #[serde(rename="checkGroupJoinRequest")]
    CheckGroupJoin {thread:Thread,user_id:String,selection_context:String},
    #[serde(rename="answerGroupJoinRequest")]
    AnswerGroupJoin {thread:Thread,user_id:String,context:String,approve:bool},
    ReadGroupMemberAdmin {thread:Thread,user_id:String},
    SetGroupMemberAdmin {thread:Thread,context:String,user_id:String,admin:bool,#[serde(deserialize_with="Option::deserialize")] rights:Option<crate::chat_flags::AdminRights>},
    ReadGroupMemberBan {thread:Thread,user_id:String},
    SetGroupMemberBan {thread:Thread,context:String,user_id:String,banned:bool},
    ReadGroupInviteChoices {thread:Thread},
    ReadGroupMemberInvite {thread:Thread,choice_context:String,user_id:String},
    InviteGroupMember {thread:Thread,context:String,user_id:String},
    ReadGroupInviteLink {thread:Thread},
    UseGroupInviteLink {thread:Thread,context:String,revoke:bool},
    ReadGroupPermissions {thread:Thread},
    SetGroupPermissions {thread:Thread,context:String,permissions:std::collections::BTreeMap<String,bool>},
    ReadGroupSlowMode {thread:Thread},
    SetGroupSlowMode {thread:Thread,context:String,seconds:u64},
    ReviewGroupJoin {account_id:String,link:String},
    JoinGroupByLink {account_id:String,context:String},
    OpenJoinedGroup {account_id:String,open_context:String},
    ReadGroupCreateChoices {account_id:String},
    ReviewGroupCreate {account_id:String,choice_context:String,user_id:String,title:String},
    CreateGroup {account_id:String,context:String},
    OpenCreatedGroup {account_id:String,open_context:String},
    ReadGroupMetadata {thread:Thread},
    StartGroupPhotoSelection {thread:Thread,request_key:String},
    GetGroupPhotoSelection {thread:Thread,request_key:String},
    CancelGroupPhotoSelection {thread:Thread,selection:String},
    DiscardGroupPhotoSelection {thread:Thread,selection:String},
    ReadGroupPhotoSelection {thread:Thread,selection:String,offset:u64,length:usize},
    PreviewGroupPhotoUpload {thread:Thread,selection:String},
    UploadGroupPhoto {thread:Thread,selection:String,context:String},
    ReadGroupPhoto {thread:Thread},
    RemoveGroupPhoto {thread:Thread,context:String},
    SetGroupTitle {thread:Thread,context:String,title:String},
    SetGroupAbout {thread:Thread,context:String,about:String},
    GetChatNotificationMode { thread: Thread },
    SetChatNotificationMode { thread: Thread, mode: crate::chat_notifications::Mode, expected_mode: crate::chat_notifications::Mode, expected_revision: String },
    ListChatNotificationExceptions { #[serde(default)] cursor: Option<String> },
    GetChatNotificationSound { thread: Thread },
    ChooseChatNotificationSound { thread: Thread, expected_revision: String },
    ResetChatNotificationSound { thread: Thread, expected_revision: String },
    GetChatWallpaper { thread: Thread },
    SetChatWallpaper {
        thread: Thread,
        expected_revision: String,
        #[serde(deserialize_with = "Option::deserialize")]
        preset: Option<crate::chat_notifications::wallpaper::Preset>,
    },
    ChooseChatWallpaper { thread: Thread, expected_revision: String },

    RefreshChatFlags { thread: Thread },
    SetChatFlag { thread: Thread, session_id: String, context_token: String, flag: crate::chat_flags::Flag, value: bool, #[serde(default)] mute_until:crate::chat_flags::End },
    SetChatAutoDelete {thread:Thread,session_id:String,context_token:String,seconds:u64},
    GetPaidReactionBalance {thread:Thread,message_id:String},
    RefreshMessagePaidReaction {thread:Thread,message_id:String,count:String,anonymous:bool},
    SendMessagePaidReaction {thread:Thread,message_id:String,session_id:String,confirmation_token:String,count:String,anonymous:bool},
    OpenMessageReactionEffect {thread:Thread,message_id:String,session_id:String,context_token:String,key:crate::reactions::Key},
    RefreshMessageReactions { thread: Thread, message_id: String },
    SetMessageReactions { thread: Thread, message_id: String, session_id: String, context_token: String, keys: Vec<crate::reactions::Key> },
    ListMessageReactors { thread: Thread, message_id: String, session_id: String, context_token: String,
        #[serde(deserialize_with = "Option::deserialize")] key: Option<crate::reactions::Key>,
        #[serde(deserialize_with = "Option::deserialize")] cursor: Option<String> },
    #[cfg(target_os = "linux")]
    ExportChat {thread:Thread, format:crate::pinned::ChatExportFormat},
    #[cfg(not(target_os = "linux"))]
    ExportChat {thread:Thread, format:String},
    StartFileSelection { thread: Thread, session_id: String, request_key: String },
    ListFileStages { thread: Thread, #[serde(deserialize_with = "Option::deserialize")] cursor: Option<String>,
        #[serde(deserialize_with = "Option::deserialize")] request_key: Option<String> },
    CancelFileSelection { thread: Thread, session_id: String, stage_id: String },
    BeginFileImport { thread: Thread, session_id: String, request_key: String, name: String, size: String,
        #[serde(default, deserialize_with = "present_file_import_purpose")]
        purpose: Option<FileImportPurpose> },
    AppendFileImport { thread: Thread, session_id: String, import_id: String, offset: String, chunk: String },
    FinishFileImport { thread: Thread, session_id: String, import_id: String },
    CancelFileImport { thread: Thread, session_id: String, import_id: String },
    EnqueueFile { thread: Thread, session_id: String, stage_id: String, caption: String, as_file: bool, spoiler: bool,
        #[serde(default)] silent: bool,
        #[serde(default, deserialize_with = "schedule_date")]
        schedule_at: Option<ch_protocol::common::Timestamp>,
        #[serde(default, deserialize_with = "present_file_reply")]
        reply_to: Option<crate::replies::Selection> },
    EnqueueVoice { thread: Thread, session_id: String, stage_id: String, reply_to: Option<crate::replies::Selection> },
    EnqueueVideoNote { thread: Thread, session_id: String, stage_id: String, reply_to: Option<crate::replies::Selection> },
    SendStagedAlbum {
        thread: Thread,
        session_id: String,
        stage_ids: Vec<String>,
        caption: String,
        #[serde(default)]
        silent: bool,
        reply_to: Option<crate::replies::Selection>,
        #[serde(default, deserialize_with = "schedule_date")]
        schedule_at: Option<ch_protocol::common::Timestamp>,
    },
    StartMediaDownload { thread: Thread, message_id: String, session_id: String, request_key: String, attachment_id: Option<String> },
    StartMediaSave {
        thread: Thread, message_id: String, session_id: String, request_key: String, attachment_id: Option<String>,
        #[serde(default, deserialize_with = "only_true")]
        choose_destination: bool,
    },
    ListMediaJobs { thread: Thread, #[serde(deserialize_with = "Option::deserialize")] cursor: Option<String>, #[serde(deserialize_with = "Option::deserialize")] request_key: Option<String> },
    CancelMediaJob { thread: Thread, session_id: String, job_id: String },
    CreatePoll { thread: Thread, question: String, options: Vec<String>, #[serde(default)] settings: crate::polls::PollSettings },
    VotePoll { thread: Thread, message_id: String, option_ids: Vec<String> },
    ClosePoll { thread: Thread, message_id: String },
    RefreshPoll { thread: Thread, message_id: String },
    ListOutbox {
        thread: Thread,
    },
    CancelOutbox {
        thread: Thread,
        id: String,
    },
    RetryOutbox {
        thread: Thread,
        id: String,
    },
    Search {
        thread: Thread,
        query: String,
        offset: u32,
        limit: u32,
        utc_offset_minutes: i32,
        #[serde(default)]
        context:crate::pinned::SearchContext,
    },
    SearchAll { account_id:Option<String>,query:String,offset:u32,utc_offset_minutes:i32 },
    AddAccount {
        plugin_id: String,
        label: Option<String>,
        settings: Object,
    },
    GetSettings {
        account_id: String,
    },
    SaveSettings {
        account_id: String,
        values: Object,
    },
    GetAuthStep {
        account_id: String,
    },
    BeginAuth {
        account_id: String,
        method: String,
    },
    SubmitAuth {
        account_id: String,
        flow: String,
        step_id: String,
        value: String,
    },
    CancelAuth {
        account_id: String,
        flow: String,
    },
}

pub(crate) fn phase(s: &PluginState) -> &'static str {
    match s {
        PluginState::Unavailable(_) => "unavailable",
        PluginState::Stopped => "stopped",
        PluginState::Starting => "starting",
        PluginState::Running { .. } => "running",
        PluginState::Restarting { .. } => "restarting",
        PluginState::Failed { .. } => "failed",
        PluginState::Incompatible { .. } => "incompatible",
        PluginState::ShuttingDown => "shutting_down",
    }
}

fn sticker_send_target<'de,D:serde::Deserializer<'de>>(decoder:D)->std::result::Result<Option<crate::pinned::StickerSendTarget>,D::Error> {crate::pinned::StickerSendTarget::deserialize(decoder).map(Some)}

// Only the seven new photo requests use this original-raw admission check. The
// development envelope's generic Value must not erase duplicate request/params/
// thread fields before the closed derived visitors see them.
pub(crate) fn valid_group_photo_transport_frame(raw:&str)->bool {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Frame {id:String,request:Request}
    serde_json::from_str::<Frame>(raw).is_ok_and(|f|!f.id.is_empty()&&f.id.len()<=128&&matches!(f.request,
        Request::StartGroupPhotoSelection {..}|Request::GetGroupPhotoSelection {..}|Request::CancelGroupPhotoSelection {..}|Request::DiscardGroupPhotoSelection {..}|Request::ReadGroupPhotoSelection {..}|Request::PreviewGroupPhotoUpload {..}|Request::UploadGroupPhoto {..}))
}

// Probe original member streams, including repeated envelope/request/method keys.
// This grants no authority and leaves unrelated methods' generic decoding intact.
pub(crate) fn valid_group_create_transport_frame(raw:&str)->bool {
    fn named(s:&str)->bool {matches!(s,"readGroupCreateChoices"|"reviewGroupCreate"|"createGroup"|"openCreatedGroup")}
    struct Probe(bool);
    impl<'de> Deserialize<'de> for Probe {
        fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
            struct Visitor;
            impl<'de> serde::de::Visitor<'de> for Visitor {
                type Value=Probe;
                fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result {f.write_str("request envelope")}
                fn visit_map<M:serde::de::MapAccess<'de>>(self,mut map:M)->std::result::Result<Probe,M::Error> {
                    let mut found=false;
                    while let Some(key)=map.next_key::<String>()? {
                        if key=="request" {found|=map.next_value::<MethodProbe>()?.0;} else {map.next_value::<serde::de::IgnoredAny>()?;}
                    }
                    Ok(Probe(found))
                }
            }
            d.deserialize_map(Visitor)
        }
    }
    struct MethodProbe(bool);
    impl<'de> Deserialize<'de> for MethodProbe {
        fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
            struct Visitor;
            impl<'de> serde::de::Visitor<'de> for Visitor {
                type Value=MethodProbe;
                fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result {f.write_str("request object")}
                fn visit_unit<E:serde::de::Error>(self)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_bool<E:serde::de::Error>(self,_:bool)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_i64<E:serde::de::Error>(self,_:i64)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_u64<E:serde::de::Error>(self,_:u64)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_f64<E:serde::de::Error>(self,_:f64)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_str<E:serde::de::Error>(self,_:&str)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_seq<S:serde::de::SeqAccess<'de>>(self,mut seq:S)->std::result::Result<MethodProbe,S::Error> {while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}Ok(MethodProbe(false))}
                fn visit_map<M:serde::de::MapAccess<'de>>(self,mut map:M)->std::result::Result<MethodProbe,M::Error> {
                    let mut found=false;
                    while let Some(key)=map.next_key::<String>()? {
                        if key=="method" {let value=map.next_value::<Value>()?;found|=value.as_str().is_some_and(named);} else {map.next_value::<serde::de::IgnoredAny>()?;}
                    }
                    Ok(MethodProbe(found))
                }
            }
            d.deserialize_any(Visitor)
        }
    }
    let found=match serde_json::from_str::<Probe>(raw) {Ok(p)=>p.0,Err(_)=>return true};
    if !found {return true;}
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Frame {id:String,request:Request}
    serde_json::from_str::<Frame>(raw).is_ok_and(|f|!f.id.is_empty()&&f.id.len()<=128&&matches!(f.request,Request::ReadGroupCreateChoices {..}|Request::ReviewGroupCreate {..}|Request::CreateGroup {..}|Request::OpenCreatedGroup {..}))
}

pub(crate) fn valid_group_join_transport_frame(raw:&str)->bool {
    fn named(s:&str)->bool {matches!(s,"reviewGroupJoin"|"joinGroupByLink"|"openJoinedGroup")}
    struct Probe(bool);
    impl<'de> Deserialize<'de> for Probe {
        fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
            struct Visitor;
            impl<'de> serde::de::Visitor<'de> for Visitor {
                type Value=Probe;
                fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result {f.write_str("request envelope")}
                fn visit_map<M:serde::de::MapAccess<'de>>(self,mut map:M)->std::result::Result<Probe,M::Error> {
                    let mut found=false;
                    while let Some(key)=map.next_key::<String>()? {
                        if key=="request" {found|=map.next_value::<MethodProbe>()?.0;} else {map.next_value::<serde::de::IgnoredAny>()?;}
                    }
                    Ok(Probe(found))
                }
            }
            d.deserialize_map(Visitor)
        }
    }
    struct MethodProbe(bool);
    impl<'de> Deserialize<'de> for MethodProbe {
        fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
            struct Visitor;
            impl<'de> serde::de::Visitor<'de> for Visitor {
                type Value=MethodProbe;
                fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result {f.write_str("request object")}
                fn visit_unit<E:serde::de::Error>(self)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_bool<E:serde::de::Error>(self,_:bool)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_i64<E:serde::de::Error>(self,_:i64)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_u64<E:serde::de::Error>(self,_:u64)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_f64<E:serde::de::Error>(self,_:f64)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_str<E:serde::de::Error>(self,_:&str)->std::result::Result<MethodProbe,E> {Ok(MethodProbe(false))}
                fn visit_seq<S:serde::de::SeqAccess<'de>>(self,mut seq:S)->std::result::Result<MethodProbe,S::Error> {while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}Ok(MethodProbe(false))}
                fn visit_map<M:serde::de::MapAccess<'de>>(self,mut map:M)->std::result::Result<MethodProbe,M::Error> {
                    let mut found=false;
                    while let Some(key)=map.next_key::<String>()? {
                        if key=="method" {let value=map.next_value::<Value>()?;found|=value.as_str().is_some_and(named);} else {map.next_value::<serde::de::IgnoredAny>()?;}
                    }
                    Ok(MethodProbe(found))
                }
            }
            d.deserialize_any(Visitor)
        }
    }
    let found=match serde_json::from_str::<Probe>(raw) {Ok(p)=>p.0,Err(_)=>return true};
    if !found {return true;}
    if raw.len()>32768 {return false;}
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Frame {id:String,request:Request}
    serde_json::from_str::<Frame>(raw).is_ok_and(|f|!f.id.is_empty()&&f.id.len()<=128&&matches!(f.request,Request::ReviewGroupJoin {..}|Request::JoinGroupByLink {..}|Request::OpenJoinedGroup {..}))
}

// Failed admissions cannot restore creation/join proofs (including malformed params,
// support/capacity errors before the common lane, and failed refreshes).
pub(crate) fn group_action_account(value:&Value)->Option<String> {
    let method=value.get("method")?.as_str()?;
    if !matches!(method,"refreshChatFlags"|"setChatFlag"|"setChatAutoDelete"|"readGroupMetadata"|"setGroupTitle"|"setGroupAbout"|"readGroupPhoto"|"removeGroupPhoto"|"startGroupPhotoSelection"|"cancelGroupPhotoSelection"|"discardGroupPhotoSelection"|"previewGroupPhotoUpload"|"uploadGroupPhoto"|"readGroupSlowMode"|"setGroupSlowMode"|"readGroupInviteLink"|"useGroupInviteLink"|"readGroupPermissions"|"setGroupPermissions"|"readGroupInviteChoices"|"readGroupMemberInvite"|"inviteGroupMember"|"readGroupMemberBan"|"setGroupMemberBan"|"readGroupMemberAdmin"|"setGroupMemberAdmin"|"readGroupJoinRequests"|"checkGroupJoinRequest"|"answerGroupJoinRequest"|"readGroupCreateChoices"|"reviewGroupCreate"|"createGroup"|"reviewGroupJoin"|"joinGroupByLink") {return None;}
    let params=value.get("params")?;
    params.get("accountId").or_else(||params.get("thread")?.get("accountId"))?.as_str().map(str::to_owned)
}

/// Duplicate-free raw transport tree. Decode member names before comparison;
/// ordinary map decoding is never the first destructive-family admission.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value=Unique;
            fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result {f.write_str("duplicate-free JSON")}
            fn visit_map<M:serde::de::MapAccess<'de>>(self,mut map:M)->std::result::Result<Unique,M::Error> {
                let mut values=Map::new();while let Some(key)=map.next_key::<String>()? {
                    if values.contains_key(&key) {return Err(serde::de::Error::custom("duplicate member"));}
                    values.insert(key,map.next_value::<Unique>()?.0);
                }Ok(Unique(Value::Object(values)))
            }
            fn visit_seq<S:serde::de::SeqAccess<'de>>(self,mut seq:S)->std::result::Result<Unique,S::Error> {
                let mut values=Vec::new();while let Some(v)=seq.next_element::<Unique>()? {values.push(v.0);}Ok(Unique(Value::Array(values)))
            }
            fn visit_str<E:serde::de::Error>(self,v:&str)->std::result::Result<Unique,E> {Ok(Unique(json!(v)))}
            fn visit_bool<E:serde::de::Error>(self,v:bool)->std::result::Result<Unique,E> {Ok(Unique(json!(v)))}
            fn visit_i64<E:serde::de::Error>(self,v:i64)->std::result::Result<Unique,E> {Ok(Unique(json!(v)))}
            fn visit_u64<E:serde::de::Error>(self,v:u64)->std::result::Result<Unique,E> {Ok(Unique(json!(v)))}
            fn visit_f64<E:serde::de::Error>(self,v:f64)->std::result::Result<Unique,E> {Ok(Unique(json!(v)))}
            fn visit_unit<E:serde::de::Error>(self)->std::result::Result<Unique,E> {Ok(Unique(Value::Null))}
        }d.deserialize_any(Visitor)
    }
}
pub(crate) fn clear_method(value:&Value)->bool {matches!(value.get("method").and_then(Value::as_str),Some("reviewClearHistory"|"clearHistory"|"clearHistoryStatus"))}
pub(crate) fn parse_clear_history(raw:&str)->Result<Request> {
    if raw.len()>128*1024 {return Err(Failure::Invalid);}
    let value=serde_json::from_str::<Unique>(raw).map_err(|_|Failure::Invalid)?.0;
    if !clear_method(&value) {return Err(Failure::Invalid);}
    let request=serde_json::from_value(value).map_err(|_|Failure::Invalid)?;
    if matches!(&request,Request::ReviewClearHistory {thread}|Request::ClearHistory {thread,..} if thread.topic_id.is_some()) {return Err(Failure::Invalid);}
    Ok(request)
}
pub(crate) fn valid_clear_history_transport_frame(raw:&str)->bool {
    // All socket envelopes now pass duplicate validation before any Value map.
    // This also closes aliases hiding a destructive method behind another key.
    let Ok(value)=serde_json::from_str::<Unique>(raw) else {return false;};
    if !clear_method(&value.0["request"]) {return true;}
    if raw.len()>128*1024 {return false;}
    #[derive(Deserialize)] #[serde(deny_unknown_fields)] struct Frame {id:String,request:Request}
    serde_json::from_str::<Frame>(raw).is_ok_and(|f|!f.id.is_empty()&&f.id.len()<=128&&matches!(&f.request,Request::ReviewClearHistory {thread}|Request::ClearHistory {thread,..} if thread.topic_id.is_none())||!f.id.is_empty()&&f.id.len()<=128&&matches!(f.request,Request::ClearHistoryStatus {..}))
}

const FORWARD_BATCH: &str = "forwardMessageToChats";

fn forward_batch_raw_method(key: &str, value: &serde_json::value::RawValue) -> bool {
    key == "method" && serde_json::from_str::<String>(value.get()).is_ok_and(|name| name == FORWARD_BATCH)
}

pub(crate) fn forward_batch_raw_present(raw: &str) -> bool {
    serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw).is_ok_and(|members| {
        members.0.iter().any(|(key, value)| forward_batch_raw_method(key, value))
    })
}

/// Inspect original members, including earlier duplicates and escaped names.
pub(crate) fn valid_forward_batch_transport_frame(raw: &str) -> bool {
    let present = serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw)
        .is_ok_and(|members| members.0.iter().any(|(key, value)| {
            forward_batch_raw_method(key, value)
                || key == "request" && forward_batch_raw_present(value.get())
        }));
    if !present {
        return true;
    }
    if raw.len() > 128 * 1024 {
        return false;
    }
    let Ok(value) = raw_value(raw) else { return false; };
    value.as_object().is_some_and(|members| members.len() == 2)
        && value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && valid_forward_batch_request(&value["request"])
}

pub(crate) fn valid_forward_batch_request(value: &Value) -> bool {
    use ch_protocol::common::is_valid_id;
    matches!(serde_json::from_value::<Request>(value.clone()), Ok(Request::ForwardMessageToChats { thread, .. })
        if is_valid_id(&thread.account_id) && is_valid_id(&thread.chat_id)
            && thread.topic_id.as_deref().is_none_or(is_valid_id))
}

fn file_import_name(name: &str) -> bool {
    matches!(name, "beginFileImport" | "appendFileImport" | "finishFileImport" | "cancelFileImport" | "enqueueVoice" | "enqueueVideoNote")
}
fn file_import_raw_method(key: &str, value: &serde_json::value::RawValue) -> bool {
    key == "method" && serde_json::from_str::<String>(value.get()).is_ok_and(|name| file_import_name(&name))
}
pub(crate) fn file_import_raw_present(raw: &str) -> bool {
    serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw).is_ok_and(|members| {
        members.0.iter().any(|(key, value)| file_import_raw_method(key, value))
    })
}
pub(crate) fn valid_file_import_request(value: &Value) -> bool {
    use ch_protocol::common::is_valid_id;
    matches!(serde_json::from_value::<Request>(value.clone()),
        Ok(Request::BeginFileImport { thread, .. } | Request::AppendFileImport { thread, .. } |
        Request::FinishFileImport { thread, .. } | Request::CancelFileImport { thread, .. } | Request::EnqueueVoice { thread, .. } | Request::EnqueueVideoNote { thread, .. })
        if is_valid_id(&thread.account_id) && is_valid_id(&thread.chat_id)
            && thread.topic_id.as_deref().is_none_or(is_valid_id))
}
pub(crate) fn valid_file_import_transport_frame(raw: &str) -> bool {
    let present = serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw)
        .is_ok_and(|members| members.0.iter().any(|(key, value)| file_import_raw_method(key, value)
            || key == "request" && file_import_raw_present(value.get())));
    if !present { return true; }
    if raw.len() > 128 * 1024 { return false; }
    let Ok(value) = raw_value(raw) else { return false; };
    value.as_object().is_some_and(|members| members.len() == 2)
        && value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && valid_file_import_request(&value["request"])
}

fn scheduled_send_raw_present(raw: &str) -> bool {
    use ch_protocol::group_create::RawMembers;
    serde_json::from_str::<RawMembers<'_>>(raw).is_ok_and(|fields| {
        fields.0.iter().any(|(name, value)| name == "method"
            && serde_json::from_str::<String>(value.get()).is_ok_and(|method| matches!(method.as_str(), "enqueueText" | "enqueueFile" | "sendStagedAlbum")))
        && fields.0.iter().any(|(name, value)| name == "params"
            && serde_json::from_str::<RawMembers<'_>>(value.get())
                .is_ok_and(|params| params.0.iter().any(|(key, _)| key == "scheduleAt")))
    })
}

pub(crate) fn valid_scheduled_text_transport_frame(raw: &str) -> bool {
    use ch_protocol::group_create::RawMembers;
    let present = serde_json::from_str::<RawMembers<'_>>(raw).is_ok_and(|fields| {
        fields.0.iter().any(|(name, value)| name == "request" && scheduled_send_raw_present(value.get()))
    });
    if !present { return true; }
    if raw.len() > 128 * 1024 { return false; }
    let Ok(value) = raw_value(raw) else { return false; };
    value.as_object().is_some_and(|members| members.len() == 2)
        && value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && matches!(serde_json::from_value::<Request>(value["request"].clone()),
            Ok(Request::EnqueueText { schedule_at: Some(_), silent: false, .. }
                | Request::EnqueueFile { schedule_at: Some(_), silent: false, .. }
                | Request::SendStagedAlbum { schedule_at: Some(_), silent: false, .. }))
}

pub(crate) fn valid_unread_attention_transport_frame(raw: &str) -> bool {
    use ch_protocol::group_create::RawMembers;
    let present = serde_json::from_str::<RawMembers<'_>>(raw).is_ok_and(|fields| {
        fields.0.iter().any(|(name, value)| name == "request"
            && serde_json::from_str::<RawMembers<'_>>(value.get()).is_ok_and(|request| {
                request.0.iter().any(|(name, value)| name == "method"
                    && serde_json::from_str::<String>(value.get()).is_ok_and(|method| {
                        matches!(method.as_str(), "listUnreadAttention" | "openUnreadAttention" | "markUnreadAttentionRead")
                    }))
            }))
    });
    if !present { return true; }
    if raw.len() > 16 * 1024 { return false; }
    let Ok(value) = raw_value(raw) else { return false; };
    value.as_object().is_some_and(|members| members.len() == 2)
        && value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && matches!(serde_json::from_value::<Request>(value["request"].clone()),
            Ok(Request::ListUnreadAttention {..} | Request::OpenUnreadAttention {..} | Request::MarkUnreadAttentionRead {..}))
}

pub(crate) fn valid_service_pin_transport_frame(raw: &str) -> bool {
    use ch_protocol::group_create::RawMembers;
    let present = serde_json::from_str::<RawMembers<'_>>(raw).is_ok_and(|fields| {
        fields.0.iter().any(|(name, value)| name == "request"
            && serde_json::from_str::<RawMembers<'_>>(value.get()).is_ok_and(|request| {
                request.0.iter().any(|(name, value)| name == "method"
                    && serde_json::from_str::<String>(value.get()).is_ok_and(|method| method == "openServicePin"))
            }))
    });
    if !present { return true; }
    if raw.len() > 16 * 1024 { return false; }
    let Ok(value) = raw_value(raw) else { return false; };
    value.as_object().is_some_and(|members| members.len() == 2)
        && value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && matches!(serde_json::from_value::<Request>(value["request"].clone()), Ok(Request::OpenServicePin {..}))
}

pub(crate) fn valid_channel_comment_transport_frame(raw: &str) -> bool {
    use ch_protocol::group_create::RawMembers;
    let present = serde_json::from_str::<RawMembers<'_>>(raw).is_ok_and(|fields| {
        fields.0.iter().any(|(name, value)| name == "request"
            && serde_json::from_str::<RawMembers<'_>>(value.get()).is_ok_and(|request| {
                request.0.iter().any(|(name, value)| name == "method"
                    && serde_json::from_str::<String>(value.get()).is_ok_and(|method| method == "sendChannelComment"))
            }))
    });
    if !present { return true; }
    if raw.len() > 128 * 1024 { return false; }
    let Ok(value) = raw_value(raw) else { return false; };
    value.as_object().is_some_and(|members| members.len() == 2)
        && value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && matches!(serde_json::from_value::<Request>(value["request"].clone()), Ok(Request::SendChannelComment {..}))
}

pub(crate) fn raw_value(raw:&str)->Result<Value> {serde_json::from_str::<Unique>(raw).map(|v|v.0).map_err(|_|Failure::Invalid)}
pub(crate) fn clear_sibling_scope(value:&Value)->Option<Option<String>> {
    let method=value.get("method").and_then(Value::as_str)?;
    if pure_authority_name(method)||method=="clearHistory" {return None;}
    let sibling=matches!(method,"reviewClearHistory"|"reviewPinnedOrder"|"reorderPinnedChats"|"reviewFolderRules"|"setChatFolderRules"|"reviewAccountSignOut"|"signOutAccount"|"readFolderManagement"|"listFolderChats")||group_action_account(value).is_some()
        ||["Group","Contact","Blocked","Profile","ChatMembers","CommonChats","AccountSessions","Username","Phone","Privacy","Ghost","TwoFactor","Settings","Auth","ChatFolder"].iter().any(|name|method.contains(name))
        ||matches!(method,"refresh"|"setAccountEnabled"|"removeAccount"|"signOut");
    if !sibling {return None;}
    let params=&value["params"];
    Some(params.get("accountId").or_else(||params.get("thread")?.get("accountId")).and_then(Value::as_str).map(str::to_owned))
}


pub(crate) fn own_profile_method(value:&Value)->bool {value.get("method").and_then(Value::as_str).is_some_and(own_profile_name)}
fn own_profile_name(name:&str)->bool {matches!(name,"readOwnProfileEdit"|"reviewOwnProfileUpdate"|"updateOwnProfile"|"ownProfileUpdateStatus"|"discardOwnProfileUpdate")}
fn own_profile_raw_present(raw:&str)->bool {
    let Ok(fields)=serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw) else {return false;};
    fields.0.iter().any(|(key,value)|key=="method"&&serde_json::from_str::<String>(value.get()).is_ok_and(|name|own_profile_name(&name))||key=="request"&&own_profile_raw_present(value.get()))
}
pub(crate) fn parse_own_profile(raw:&str)->Result<Request> {
    let value=raw_value(raw)?;
    if raw.len()>128*1024||!own_profile_method(&value) {return Err(Failure::Invalid);}
    serde_json::from_value(value).map_err(|_|Failure::Invalid)
}
pub(crate) fn valid_own_profile_transport_frame(raw:&str)->bool {
    if !own_profile_raw_present(raw) {return true;}
    if raw.len()>128*1024 {return false;}
    let Ok(value)=raw_value(raw) else {return false;};
    value.as_object().is_some_and(|object|object.len()==2&&object.contains_key("id")&&object.contains_key("request"))
        &&value["id"].as_str().is_some_and(|id|!id.is_empty()&&id.len()<=128)
        &&serde_json::to_string(&value["request"]).is_ok_and(|request|parse_own_profile(&request).is_ok())
}

fn leave_name(name:&str)->bool {matches!(name,"reviewChatLeave"|"discardChatLeave"|"leaveChat"|"chatLeaveStatus")}
pub(crate) fn leave_method(value:&Value)->bool {value.get("method").and_then(Value::as_str).is_some_and(leave_name)}
pub(crate) fn leave_lookup_raw(raw:&str)->bool {raw_methods_all(raw,pure_authority_name)}
/// Only established retained lookups/exact unused-token cleanup are globally
/// side-effect free on rejection. Managed file-selection cleanup is not one.
pub(crate) fn retained_lookup_raw(raw:&str)->bool {
    raw_methods_all(raw,|name|cached_thumbnail_read_or_cleanup(name)||matches!(name,"getGhostMode"|"getCacheUsage"|"chatLeaveStatus"|"discardChatLeave"|"clearHistoryStatus"|"ownProfileUpdateStatus"|"discardOwnProfileUpdate"|"pinnedOrderStatus"|"discardPinnedOrder"|"folderRulesStatus"|"discardFolderRules"|"accountSignOutStatus"|"discardAccountSignOut"))
}
fn local_folder_name(name: &str) -> bool {
    matches!(name, "listLocalFolders" | "saveLocalFolders" | "listLocalFolderChats"
        | "getLocalFolderMembership" | "setLocalFolderMembership")
}

pub(crate) fn local_folders_raw(raw: &str) -> bool {
    if raw.len() > 256 * 1024 || !raw_methods_all(raw, local_folder_name) {
        return false;
    }
    let Ok(value) = raw_value(raw) else { return false; };
    value.as_object().is_some_and(|members| members.len() == 2)
        && value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        && value["request"]["method"].as_str().is_some_and(local_folder_name)
        && serde_json::from_value::<Request>(value["request"].clone()).is_ok()
}

fn cached_thumbnail_read_or_cleanup(name:&str)->bool {matches!(name,"openChatThumbnail"|"closeCachedMedia")}
/// Only an exact, closed local request can bypass remote authority admission.
fn local_chat_request(raw: &str, family: impl Fn(&str) -> bool) -> Option<Request> {
    if raw.len() > 128 * 1024 || !raw_methods_all(raw, family) {
        return None;
    }
    let value = raw_value(raw).ok()?;
    let request = if value.get("request").is_some() {
        if !value.as_object().is_some_and(|members| members.len() == 2)
            || !value["id"].as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128)
        {
            return None;
        }
        value["request"].clone()
    } else {
        value
    };
    serde_json::from_value(request).ok()
}

pub(crate) fn local_chat_notification_raw(raw: &str) -> bool {
    let Some(request) = local_chat_request(raw, |name| matches!(name,
        "getChatNotificationMode" | "setChatNotificationMode" | "listChatNotificationExceptions"
        | "getChatNotificationSound" | "chooseChatNotificationSound" | "resetChatNotificationSound"))
    else { return false; };
    use crate::chat_notifications::{valid_cursor, valid_revision, validated};
    match request {
        Request::GetChatNotificationMode {thread} | Request::GetChatNotificationSound {thread} => {
            validated(&thread).is_ok()
        }
        Request::SetChatNotificationMode {thread,expected_revision,..}
            | Request::ChooseChatNotificationSound {thread,expected_revision}
            | Request::ResetChatNotificationSound {thread,expected_revision} => {
            validated(&thread).is_ok() && valid_revision(&expected_revision)
        }
        Request::ListChatNotificationExceptions {cursor} => valid_cursor(cursor.as_deref()),
        _ => false,
    }
}
pub(crate) fn chat_wallpaper_method(value: &Value) -> bool {
    value.get("method").and_then(Value::as_str).is_some_and(chat_wallpaper_name)
}

fn chat_wallpaper_name(name: &str) -> bool {
    matches!(name, "getChatWallpaper" | "setChatWallpaper" | "chooseChatWallpaper")
}

pub(crate) fn local_chat_wallpaper_raw(raw: &str) -> bool {
    use crate::chat_notifications::{valid_revision, validated};
    match local_chat_request(raw, chat_wallpaper_name) {
        Some(Request::GetChatWallpaper { thread }) => validated(&thread).is_ok(),
        Some(Request::SetChatWallpaper { thread, expected_revision, .. }
            | Request::ChooseChatWallpaper { thread, expected_revision }) =>
                validated(&thread).is_ok() && valid_revision(&expected_revision),
        _ => false,
    }
}

fn raw_methods_all(raw:&str,predicate:impl Fn(&str)->bool)->bool {
    fn methods(raw:&str,found:&mut Vec<String>)->bool {
        let Ok(fields)=serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw) else {return false;};
        for (key,value) in fields.0 {
            if key=="method" {let Ok(name)=serde_json::from_str::<String>(value.get()) else {return false;};found.push(name);}
            if key=="request"&&!methods(value.get(),found) {return false;}
        }true
    }
    let mut names=Vec::new();methods(raw,&mut names)&&!names.is_empty()&&names.iter().all(|name|predicate(name))
}
pub(crate) fn parse_chat_leave(raw:&str)->Result<Request> {
    if raw.len()>128*1024 {return Err(Failure::Invalid);}
    let value=raw_value(raw)?;
    if !leave_method(&value) {return Err(Failure::Invalid);}
    let request=serde_json::from_value(value).map_err(|_|Failure::Invalid)?;
    if matches!(&request,Request::ReviewChatLeave {thread}|Request::DiscardChatLeave {thread,..}|Request::LeaveChat {thread,..} if thread.topic_id.is_some()) {return Err(Failure::Invalid);}
    Ok(request)
}
pub(crate) fn valid_chat_leave_transport_frame(raw:&str)->bool {
    let Ok(value)=raw_value(raw) else {return false;};
    if !value["request"].is_object() {return false;}
    if !leave_method(&value["request"]) {return true;}
    raw.len()<=128*1024&&value.as_object().is_some_and(|o|o.len()==2&&o.contains_key("id")&&o.contains_key("request"))
        &&value["id"].as_str().is_some_and(|id|!id.is_empty()&&id.len()<=128)
        &&serde_json::to_string(&value["request"]).is_ok_and(|raw|parse_chat_leave(&raw).is_ok())
}
pub(crate) fn leave_sibling_scope(value:&Value)->Option<Option<String>> {
    // Established retained lookup and exact-token cleanup do not produce
    // profile authority, despite matching the broad sibling "Profile" name.
    if value.get("method").and_then(Value::as_str).is_some_and(pure_authority_name) {return None;}
    if leave_method(value) {
        return Some(value["params"]["thread"]["accountId"].as_str().map(str::to_owned));
    }
    clear_sibling_scope(value)
}

// Closed original-raw ADR0075 requests; no Value projection can mint authority.
pub(crate) fn pinned_order_method(value: &Value) -> bool {
    value["method"].as_str().is_some_and(|name| matches!(name,
        "reviewPinnedOrder"|"discardPinnedOrder"|"reorderPinnedChats"|"pinnedOrderStatus"))
}
pub(crate) fn pure_authority_name(name: &str) -> bool {
    local_folder_name(name) || cached_thumbnail_read_or_cleanup(name)||matches!(name,"getCacheUsage"|"chatLeaveStatus"|"discardChatLeave"|"clearHistoryStatus"|
        "ownProfileUpdateStatus"|"discardOwnProfileUpdate"|"pinnedOrderStatus"|"discardPinnedOrder"|"folderRulesStatus"|"discardFolderRules"|"accountSignOutStatus"|"discardAccountSignOut"|
        "discardGroupPhotoSelection"|"listStickerSendReceipts")
}
pub(crate) fn parse_pinned_order(raw: &str) -> Result<Request> {
    if raw.len()>132*1024 {return Err(Failure::Invalid);}
    let value=raw_value(raw)?;
    if !pinned_order_method(&value) {return Err(Failure::Invalid);}
    serde_json::from_value(value).map_err(|_|Failure::Invalid)
}
pub(crate) fn valid_pinned_order_transport_frame(raw: &str) -> bool {
    let Ok(value)=raw_value(raw) else {return false;};
    if !pinned_order_method(&value["request"]) {return true;}
    raw.len()<=132*1024&&value.as_object().is_some_and(|o|o.len()==2&&o.contains_key("id")&&o.contains_key("request"))
        &&value["id"].as_str().is_some_and(|id|!id.is_empty()&&id.len()<=128)
        &&serde_json::to_string(&value["request"]).is_ok_and(|raw|parse_pinned_order(&raw).is_ok())
}
/// Scan every original method ancestor and account candidate, including escaped
/// aliases and duplicates, before ordinary map decoding or request validation.
/// None = unrelated/pure; Some(None) = unresolved account, conservatively all.
pub(crate) fn pinned_order_raw_scope(raw: &str) -> Option<Option<String>> {
    #[derive(Default)] struct Scan {methods:Vec<String>,accounts:Vec<String>,bad:bool}
    fn walk(raw:&str,scan:&mut Scan,depth:usize) {
        if depth>16 {scan.bad=true;return;}
        let Ok(fields)=serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw) else {scan.bad=true;return;};
        for (key,value) in fields.0 {
            match key.as_str() {
                "method"=>match serde_json::from_str::<String>(value.get()) {Ok(name)=>scan.methods.push(name),Err(_)=>scan.bad=true},
                "accountId"=>match serde_json::from_str::<String>(value.get()) {Ok(id) if ch_protocol::common::is_valid_id(&id)=>scan.accounts.push(id),_=>scan.bad=true},
                "request"|"params"|"thread"=>walk(value.get(),scan,depth+1),
                _=>{},
            }
        }
    }
    let mut scan=Scan::default();walk(raw,&mut scan,0);
    if serde_json::from_str::<Value>(raw).is_ok()&&!scan.methods.is_empty()&&scan.methods.iter().all(|name|pure_authority_name(name)) {return None;}
    let authority=scan.methods.iter().any(|name| {
        if pure_authority_name(name) {return false;}
        let probe=json!({"method":name,"params":{"accountId":"probe"}});
        matches!(name.as_str(),"reviewPinnedOrder"|"reorderPinnedChats"|"leaveChat"|"reviewChatLeave"|"clearHistory")
            ||clear_sibling_scope(&probe).is_some()
    });
    if !authority&&!scan.bad&&!scan.methods.is_empty() {return None;}
    let accounts:std::collections::BTreeSet<_>=scan.accounts.iter().cloned().collect();
    // Duplicate account members are ambiguous even when their values are equal.
    Some((!scan.bad&&scan.accounts.len()==1&&accounts.len()==1).then(||accounts.into_iter().next().unwrap()))
}

// Closed original-raw ADR0076 requests: selectors and change DTOs never mint authority.
pub(crate) fn folder_rules_method(value:&Value)->bool {
    value["method"].as_str().is_some_and(|name|matches!(name,
        "reviewFolderRules"|"discardFolderRules"|"setChatFolderRules"|"folderRulesStatus"))
}
pub(crate) fn parse_folder_rules(raw:&str)->Result<Request> {
    if raw.len()>132*1024 {return Err(Failure::Invalid);}
    let value=raw_value(raw)?;
    if !folder_rules_method(&value) {return Err(Failure::Invalid);}
    serde_json::from_value(value).map_err(|_|Failure::Invalid)
}
pub(crate) fn valid_folder_rules_transport_frame(raw:&str)->bool {
    let Ok(value)=raw_value(raw) else {return false;};
    if !folder_rules_method(&value["request"]) {return true;}
    raw.len()<=132*1024&&value.as_object().is_some_and(|o|o.len()==2&&o.contains_key("id")&&o.contains_key("request"))
        &&value["id"].as_str().is_some_and(|id|!id.is_empty()&&id.len()<=128)
        &&serde_json::to_string(&value["request"]).is_ok_and(|raw|parse_folder_rules(&raw).is_ok())
}

/// Deny-only selector for every declared original method ancestor, including
/// duplicate/escaped names. It cannot grant a context or collapse bad params.
pub(crate) fn folder_rules_authority_raw(raw:&str)->bool {
    fn walk(raw:&str,depth:usize)->bool {
        if depth>16 {return true;}
        let Ok(fields)=serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw) else {return false;};
        fields.0.iter().any(|(key,value)|key=="method"&&serde_json::from_str::<String>(value.get()).is_ok_and(|name|matches!(name.as_str(),"reviewFolderRules"|"setChatFolderRules"))
            ||key=="request"&&walk(value.get(),depth+1))
    }
    walk(raw,0)
}

// Closed original-raw ADR0077 operations; syntax never grants lifecycle/cleanup authority.
pub(crate) fn account_sign_out_method(value:&Value)->bool {
    value["method"].as_str().is_some_and(|name|matches!(name,
        "reviewAccountSignOut"|"discardAccountSignOut"|"signOutAccount"|"accountSignOutStatus"))
}
pub(crate) fn parse_account_sign_out(raw:&str)->Result<Request> {
    if raw.len()>132*1024 {return Err(Failure::Invalid);}
    let value=raw_value(raw)?;
    if !account_sign_out_method(&value) {return Err(Failure::Invalid);}
    serde_json::from_value(value).map_err(|_|Failure::Invalid)
}
pub(crate) fn valid_account_sign_out_transport_frame(raw:&str)->bool {
    let Ok(value)=raw_value(raw) else {return false;};
    if !account_sign_out_method(&value["request"]) {return true;}
    raw.len()<=132*1024&&value.as_object().is_some_and(|o|o.len()==2&&o.contains_key("id")&&o.contains_key("request"))
        &&value["id"].as_str().is_some_and(|id|!id.is_empty()&&id.len()<=128)
        &&serde_json::to_string(&value["request"]).is_ok_and(|raw|parse_account_sign_out(&raw).is_ok())
}
/// Every original account candidate is considered before duplicate collapse.
/// Pure retained lookup/exact cleanup never becomes a new admission on failure.
pub(crate) fn account_sign_out_raw_scope(raw:&str)->Option<Option<String>> {
    if local_chat_notification_raw(raw) || local_chat_wallpaper_raw(raw) { return None; }
    #[derive(Default)] struct Scan {methods:Vec<String>,accounts:Vec<String>,bad:bool}
    fn walk(raw:&str,scan:&mut Scan,depth:usize) {
        if depth>16 {scan.bad=true;return;}
        let Ok(fields)=serde_json::from_str::<ch_protocol::group_create::RawMembers<'_>>(raw) else {scan.bad=true;return;};
        for (key,value) in fields.0 {
            match key.as_str() {
                "method"=>match serde_json::from_str::<String>(value.get()) {Ok(name)=>scan.methods.push(name),Err(_)=>scan.bad=true},
                "accountId"=>match serde_json::from_str::<String>(value.get()) {Ok(id) if ch_protocol::common::is_valid_id(&id)=>scan.accounts.push(id),_=>scan.bad=true},
                "request"|"params"|"thread"=>walk(value.get(),scan,depth+1),_=>{},
            }
        }
    }
    let mut scan=Scan::default();walk(raw,&mut scan,0);
    if serde_json::from_str::<Value>(raw).is_ok()&&!scan.methods.is_empty()&&scan.methods.iter().all(|name|pure_authority_name(name)) {return None;}
    let scoped=!scan.accounts.is_empty()||scan.bad||scan.methods.is_empty()||scan.methods.iter().any(|name| {
        !pure_authority_name(name)&&clear_sibling_scope(&json!({"method":name,"params":{"accountId":"probe"}})).is_some()
    });
    if !scoped {return None;}
    Some((!scan.bad&&scan.accounts.len()==1).then(||scan.accounts.remove(0)))
}
