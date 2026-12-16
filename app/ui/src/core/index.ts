import type { ChatWallpaperChoice, ChatWallpaperMethod, ChatWallpaperView, WallpaperPreset, WallpaperThread } from "./chatWallpaper";
import type { LocalFolderEdit, LocalFolderMembershipView, LocalFolderMethod, LocalFolderPage, LocalFoldersView } from "./localFolders";
import type { ClearLocalActivity, LocalActivityMethod, LocalActivityView } from "./localActivity";
import type { ChatNotificationMethod, NotificationExceptionsPage, NotificationExceptionsParams, NotificationModeView, NotificationSoundView, SetChatNotificationSound,
  NotificationThread, SetChatNotificationMode } from "./chatNotifications";
import type { NativeFileDrop } from "./nativeFileDrop";
import type { AppendFileImport, BeginFileImport, FileImportMethod, FileImportTarget, RecordingEnqueue } from "./fileImport";
import type { ConversationRead } from "./conversationRead";
import type { DownloadDestination, DownloadDestinationMethod } from "./downloadDestination";
import type { NativeDatabaseBackup } from "./databaseBackup";
import type { ForwardBatchRequest, ForwardBatchResult, ForwardReview, ForwardReviewRequest } from "./messageForward";
import type { AppPreferences, PreferencesView } from "../preferences/model";
import type { GifSearch, GifSearchPage, GifSend, SavedGifSelection, SavedGifs } from "./savedGifs";
import type { EmojiPackList, EmojiPackView, EmojiSource } from "./emojiMedia";
import type {
  CategoryTarget, PersonCategories, RelationshipCategories, RelationshipChats, RelationshipMethod,
  SaveRelationshipCategories, SetPersonCategories,
} from "./relationshipCategories";
export type { AppPreferences, PreferencesView } from "../preferences/model";

// JSON contract shared by the desktop and development adapters. See docs/app-api.md.
export type Json = null | boolean | number | string | Json[] | JsonObject;
export interface JsonObject { [key: string]: Json }

// All identifiers are scoped, opaque strings. Millis is a signed decimal Unix timestamp.
export type Millis = string;
export interface ThreadKey {
  accountId: string;
  chatId: string;
  topicId: string | null;
}

export type UnreadAttentionKind = "mention" | "reaction";
export interface UnreadAttentionScope { thread: ThreadKey; kind: UnreadAttentionKind }
export interface UnreadAttentionList { reviewId: string; messageIds: string[]; complete: boolean }
export type UnreadAttentionMethod = "listUnreadAttention" | "openUnreadAttention" | "markUnreadAttentionRead";

export interface PluginSummary {
  pluginId: string;
  name: string;
  brandColor: string | null;
  phase: "unavailable" | "stopped" | "starting" | "running" | "restarting"
    | "failed" | "incompatible" | "shutting_down";
  capabilities: Record<string, boolean | JsonObject> | null;
  negotiatedApi?: {major:number;minor:number} | null;
  authMethods: string[];
  settingsSchema: JsonObject | null;
}

export interface AccountSummary {
  accountId: string;
  pluginId: string;
  label: string | null;
  enabled: boolean;
  phase: "stopped" | "starting" | "running" | "stopping";
  state: string;
  reconnecting: boolean;
}

export interface Inventory {
  plugins: PluginSummary[];
  accounts: AccountSummary[];
  mediaAccess: MediaAccess;
  composerAccess: { chooseFile: boolean; batchForward?: true; silentText?: true; silentFile?: true; silentAlbum?: true; albumReply?: true; importFile?: true; voiceUpload?: true; videoNoteUpload?: true; scheduleText?: true; scheduleFile?: true; scheduleFileReply?: true; scheduleAlbum?: true; unreadAttention?: true; servicePin?: true };
}

export interface MediaAccess { saveCopy: boolean }
export interface MediaJobError {
  code: CoreFailure["code"];
  reason: "notCached" | "unsafeCache" | "changed" | "tooLarge" | "destinationExists"
    | "unsupportedDestination" | "unavailable" | "internal";
  outcomeUnknown: boolean;
}
export interface MediaJob {
  id: string;
  sessionId: string;
  requestKey: string;
  thread: ThreadKey;
  messageId: string;
  attachmentId?: string;
  kind: "download" | "save";
  state: "queued" | "running" | "choosing" | "committing" | "cancelling"
    | "succeeded" | "failed" | "cancelled" | "unknown";
  cancelRequested: boolean;
  doneBytes: string | null;
  totalBytes: string | null;
  error: MediaJobError | null;
}
export interface MediaJobPage {
  sessionId: string;
  jobs: MediaJob[];
  nextCursor: string | null;
  remainingRequestKeys: number;
}
export interface MediaStart {
  thread: ThreadKey;
  messageId: string;
  attachmentId?: string;
  sessionId: string;
  requestKey: string;
}

export type IngressState = "choosing" | "copying" | "ready" | "verifying" | "enqueuing"
  | "enqueued" | "admissionUnknown" | "cancelling" | "cancelled" | "failed"
  | "albumSending" | "albumSent" | "albumUnknown";
export interface FileStage {
  voice?: true;
  videoNote?: true;
  stageId: string;
  sessionId: string;
  requestKey: string | null;
  thread: ThreadKey;
  state: IngressState;
  name: string | null;
  bytes: string | null;
  format: "jpeg" | "png" | "mp4" | "other" | null;
  copiedBytes: string | null;
  outboxId: string | null;
  outboxRow: "present" | "missing" | "unchecked" | null;
  error: { code: CoreFailure["code"]; reason: "unavailable" | "chooserUncertain" | "unsafeSource" | "invalidVideo"
    | "sourceChanged" | "stageChanged" | "tooLarge" | "capacity" | "targetChanged" | "interrupted"
    | "storage" | "admissionUnknown" | "integrity"; outcomeUnknown: boolean } | null;
}
export interface FileStagePage {
  sessionId: string;
  items: FileStage[];
  nextCursor: string | null;
  remainingRequestKeys: number;
}

export type StagedAlbumReceipt = { status: "sent"; messageId: string }
  | { status: "scheduled"; scheduleAt: string; scheduledMessageIds: string[] };

export interface ChatSummary {
  thread: ThreadKey;
  title: string | null;
  kind: string;
  archived: boolean;
  pinned: boolean | null;
  muted: boolean | null;
  canPost: boolean | null;
  isForum: boolean | null;
  unreadCount: number;
  unreadMentions?: number;
  unreadReactions?: number;
  markedUnread: boolean | null;
  lastMessageAt: Millis | null;
  lastMessagePreview: string | null;
  lastMessageKind: string | null;
  lastMessageServiceAction?: import("./serviceActions").ServiceAction;
  lastMessageThumbnail?: import("./chatThumbnails").ChatThumbnail;
  draftPreview?: string;
  lastMessageSender?: string;
  lastMessageFromSelf?: true;
}
export interface BasePermissions {invite_users:boolean;pin_messages:boolean;change_info:boolean}
export interface SendingPermissions {send_plain:boolean;send_photos:boolean;send_videos:boolean;send_roundvideos:boolean;send_audios:boolean;send_voices:boolean;send_docs:boolean;send_sticker_group:boolean;embed_links:boolean;send_polls:boolean;send_reactions:boolean}
// Runtime observations contain exactly the three base keys or all fourteen keys.
export type GroupPermissions=BasePermissions & Partial<SendingPermissions>;
export interface GroupInviteCandidate {userId:string;label:string;username:string|null}
export interface GroupInviteChoices {thread:ThreadKey;choiceContext:string|null;items:GroupInviteCandidate[]}
export interface AdminRights {change_info:boolean;delete_messages:boolean;ban_users:boolean;invite_users:boolean;pin_messages:boolean;add_admins:boolean;manage_call:boolean;manage_topics:boolean}
export interface JoinRequestRow {userId:string;userLabel:string|null;requestedAt:string|null;about:string|null}
export interface GroupJoinRequestsPage {thread:ThreadKey;requests:JoinRequestRow[];nextCursor:string|null;selectionContext:string|null}
export interface GroupJoinRequestView {thread:ThreadKey;userId:string;context:string|null;title:string|null;userLabel:string|null;kind:"supergroup"|null;state:"pending"|"already_member"|"unavailable";requestedAt:string|null;about:string|null;canApprove:boolean;canDecline:boolean}
export interface GroupMemberAdminView {thread:ThreadKey;userId:string;context:string|null;title:string|null;userLabel:string|null;kind:"supergroup"|null;state:"member"|"admin"|"unavailable";rights:AdminRights|null;grantable:AdminRights|null;rank:string|null;canSet:boolean;canDemote:boolean}
export interface GroupMemberBanView {thread:ThreadKey;userId:string;context:string|null;title:string|null;userLabel:string|null;kind:"supergroup"|null;state:"member"|"permanently_banned"|"unavailable";canSet:boolean}
export interface GroupMemberInviteView {thread:ThreadKey;userId:string;context:string|null;title:string|null;userLabel:string|null;kind:"basicGroup"|"supergroup"|null;eligibility:"eligible"|"already_member"|"unavailable";canInvite:boolean}
export interface GroupPermissionsView {thread:ThreadKey;context:string|null;title:string|null;kind:"basicGroup"|"supergroup"|null;permissions:GroupPermissions|null;keys:string[];writableKeys:string[];canSet:boolean}
export interface GroupInviteLinkView {thread:ThreadKey;context:string|null;title:string|null;kind:"basicGroup"|"supergroup"|"broadcast"|null;link:string|null;canReuse:boolean;canRotate:boolean}
export interface PhotoSelection {selection:string;thread:ThreadKey;state:"choosing"|"copying"|"ready"|"cancelled"|"failed"|"claimed"|"consumed";name:string|null;size:number|null;width:number|null;height:number|null;error:string|null}
export interface GroupJoinReview {accountId:string;context:string|null;chatId:string|null;title:string|null;about:string|null;kind:"supergroup"|"basicGroup"|"broadcast"|null;state:"eligible"|"alreadyMember"|"unavailable";canJoin:boolean}
export interface GroupCreateCandidate {userId:string;label:string;username:string|null}
export interface GroupCreateChoices {accountId:string;choiceContext:string|null;items:GroupCreateCandidate[]}
export interface GroupCreateReview {accountId:string;context:string|null;title:string;userId:string;userLabel:string|null;kind:"basicGroup"|null;autoDeleteSeconds:number|null;canCreate:boolean}
export interface GroupPhotoUploadView {thread:ThreadKey;selection:string;context:string;title:string;kind:"supergroup";current:"present"|"absent";operation:"replace"|"set";name:string;size:number;width:number;height:number}
export interface PhotoSelectionChunk {selection:string;offset:number;total:number;bytesBase64:string;eof:boolean}
export interface ChatLeaveReview {thread:ThreadKey;accountLabel:string;peerLabel:string|null;kind:"basicGroup"|"supergroup"|"broadcast"|null;context:string|null;canLeave:boolean}
export interface ChatLeaveReceipt {thread:ThreadKey;attempt:string;status:"pending"|"acknowledged"|"unknown"}
export interface ClearHistoryReview {thread:ThreadKey;accountLabel:string;peerLabel:string|null;kind:"dm"|"basicGroup"|null;boundaryId:string|null;context:string|null;canClear:boolean}
export interface ClearHistoryReceipt {thread:ThreadKey;attempt:string;status:"pending"|"acknowledged"|"unknown"}
export interface GroupPhotoView {thread:ThreadKey;context:string|null;title:string|null;kind:"supergroup"|null;state:"present"|"absent"|"unavailable";canRemove:boolean}
export interface GroupSlowModeView {thread:ThreadKey;context:string|null;title:string|null;seconds:number|null;choices:number[];canSet:boolean}
export interface GroupMetadataView {thread:ThreadKey;context:string|null;title:string|null;about:string|null;kind:"basicGroup"|"supergroup"|"broadcast"|null;canEditTitle:boolean;canEditAbout:boolean}
export interface FolderMember {memberId:string;title:string|null;pinned:boolean;excluded:boolean}
export interface FolderChoice {choiceId:string;title:string|null;kind:string}
export interface ManualFolder {folderId:string;title:string;canRename:boolean;canDelete:boolean;canSetChats:boolean;members:FolderMember[]}
export type MaxFolderRules = Pick<FolderRules,"includeKinds"|"excludeMuted"|"excludeRead">;
export interface MaxRuleFolder {folderId:string;title:string;rules:MaxFolderRules}
export interface FolderManagementView {accountId:string;query:string;context:string|null;canCreate:boolean;manualFolders:ManualFolder[];maxRuleFolders?:MaxRuleFolder[];choices:FolderChoice[];choicesTruncated:boolean}
export interface FolderSummary {folderId:string;title:string;emoticon:string|null;position:string|null;kind:string;matching:string;isShared:boolean|null}
export interface FolderCacheView {accountId:string;context:string|null;status:"cached"|"refreshed";items:FolderSummary[]}
export interface FolderChatsView {accountId:string;folderId:string;context:string;query:string;items:{chat:ChatSummary;folderPinned:boolean}[];
  stats:{known:string;unknown:string;missingExplicit:string};truncated:boolean}

export interface Utf16Span {
  offset: number;
  length: number;
}

export interface TextEntity extends Utf16Span {
  type: string;
  url?: string;
  userId?: string;
  language?: string;
  customEmojiId?: string;
  collapsed?: boolean;
}

export interface Attachment {
  kind: string;
  name: string | null;
  mime: string | null;
  bytes: string | null;
  width: number | null;
  height: number | null;
  durationSeconds: number | null;
  hasSpoiler: boolean;
}

export interface AlbumAttachment extends Attachment { attachmentId: string }

export interface PollOptionSnapshot {
  id: string; text: string; votes: string | null; chosen: boolean | null; correct: boolean | null;
}
export interface PollSnapshot {
  id: string | null; question: string; options: PollOptionSnapshot[]; totalVoters: string | null;
  closed: boolean; multiple: boolean; quiz: boolean; anonymous: boolean; closeAt: Millis | null;
  solution: string | null; solutionEntities: TextEntity[];
}
export interface PollResult { poll: PollSnapshot | null }

export type OrdinaryReactionKey = { kind: "emoji"; emoji: string } | { kind: "custom"; id: string };
export interface ReactionItem { key: OrdinaryReactionKey; count: string | null; mine: boolean | null }
export interface ReactionSnapshot { items: ReactionItem[] }
export interface ReactionAvailability {
  keys: OrdinaryReactionKey[] | null;
  allowCustom: boolean;
  maxPerMessage: string | null;
}
export interface ReactionContext {
  sessionId: string;
  contextToken: string | null;
  expiresAt: Millis | null;
  snapshot: ReactionSnapshot | null;
  availability: ReactionAvailability | null;
  canSet: boolean;
}
export interface PaidReactionReview {sessionId:string;confirmationToken:string;expiresAt:Millis;balance:string;currency:"XTR";cost:string;count:string;anonymous:boolean}
export interface PaidReactionReceipt {snapshot:ReactionSnapshot|null;receipt:{count:string;anonymous:boolean;myCount:string}}
export interface ReactorItem { userId: string; key: OrdinaryReactionKey; name: string | null; at: Millis | null }

export interface Message {
  replyTo: { messageId: string; chatId: string | null } | null;
  rowKey: string;
  messageId: string;
  topicId: string | null;
  direction: "in" | "out";
  sentAt: Millis;
  senderName: string | null;
  text: string | null;
  entities: TextEntity[];
  mediaKind: string | null;
  attachment?: Attachment | null;
  groupedId?: string;
  attachments?: AlbumAttachment[];
  attachmentCount?: number;
  commentCount?: number;
  serviceAction?: import("./serviceActions").ServiceAction;
  poll?: PollSnapshot | null;
  reactions?: ReactionSnapshot | null;
  edited: boolean;
  deleted: boolean;
  delivery: string | null;
  isPinned?: boolean;
  inlineButtons?: InlineCallbackButton[];
}

export type HistoryItem =
  | { kind: "message"; message: Message }
  | { kind: "gap"; gapId: string };

export interface HistorySample {
  thread: ThreadKey;
  beforeAt: string;
  historyGeneration: string;
  items: { messageId: string; sentAt: string; text: string | null; senderName: string | null; hasAttachment: boolean }[];
}

export interface HistoryPage {
  readSelection?: ReplySelection;
  readScopeRevision?: string;
  readScopeIdentity?: string;
  historyGeneration?:string|null;
  timestampHistory?: "partial" | "noProgress";
  target?: string | null;
  ownerContext: ReplyOwnerContext | null;
  items: HistoryItem[];
  moreOlder: boolean;
  moreNewer: boolean;
}

export interface ScheduledRow {
  scheduledId: string; scheduledAt: string | null; text: string | null; mediaKind: string | null;
  unsupportedReason: "unsupportedMessage" | "unavailableTime" | null; canManage: boolean; canEdit?: boolean;
}
export interface ScheduledMessagesView { thread: ThreadKey; items: ScheduledRow[]; coverage: "complete"; actionContext: string | null }
export interface ScheduledSelection { scheduledId: string; actionContext: string }

export interface PinnedPreview {
  messageId: string; topicId: string | null; direction: "in" | "out"; sentAt: Millis;
  senderName: string | null; text: string | null; entities: TextEntity[];
  mediaKind: string | null; attachment: Attachment | null;
  cachedContext?: string | null;
}
export interface PinnedPage { historyGeneration?:string|null;thread: ThreadKey; items: PinnedPreview[]; nextCursor: string | null }

export interface ProfileSummary {
  userId: string; displayName: string;
  firstName: string | null; lastName: string | null; username: string | null;
  phone: string | null; bio: string | null; birthday: string | null;
  isBlocked: boolean | null; isContact: boolean | null; isPremium: boolean | null;
  commonChatsCount: string | null;
  status: { state: string; lastSeenAt: Millis | null; until: Millis | null } | null;
}
export interface ProfilePhotoView {accountId:string;userId:string;descriptor:CachedMediaDescriptor|null}
export interface ProfileView { accountId: string; profile: ProfileSummary; photoContext: string | null; userContext?: string | null; contactContext?: string | null }

export type FolderRuleKind="contacts"|"non_contacts"|"groups"|"channels"|"bots";
export interface FolderRules {includeKinds:FolderRuleKind[];excludeMuted:boolean;excludeRead:boolean;excludeArchived:boolean}
export type FolderRuleChanges=Partial<FolderRules>;
export interface FolderReferenceCounts {included:number;pinned:number;excluded:number}
export interface FolderRulesView {accountId:string;accountLabel:string;folderId:string;folderTitle:string|null;rules:FolderRules|null;referenceCounts:FolderReferenceCounts|null;context:string|null;canEdit:boolean}
export interface FolderRulesReceipt {accountId:string;attempt:string;status:"pending"|"acknowledged"|"unknown"}
export interface AccountSignOutView {accountId:string;accountLabel:string;userLabel:string|null;context:string|null;canSignOut:boolean}
export interface AccountSignOutReceipt {accountId:string;attempt:string;status:"pending"|"acknowledged"|"unknown"}
export type PinnedOrderKind="user"|"bot"|"savedMessages"|"basicGroup"|"supergroup"|"broadcast";
export interface PinnedOrderItem {itemId:string;label:string;kind:PinnedOrderKind}
export interface PinnedOrderView {accountId:string;accountLabel:string;folder:"inbox";items:PinnedOrderItem[];context:string|null;canReorder:boolean}
export interface PinnedOrderReceipt {accountId:string;attempt:string;status:"pending"|"acknowledged"|"unknown"}
export interface OwnProfileFields {firstName:string;lastName:string;bio:string}
export type OwnProfileField="firstName"|"lastName"|"bio";
export type OwnProfileIntent={kind:"preserve"}|{kind:"set";value:string};
export type OwnProfileClearIntent=OwnProfileIntent|{kind:"clear"};
export interface OwnProfileChange {firstName:OwnProfileIntent;lastName:OwnProfileClearIntent;bio:OwnProfileClearIntent}
export interface OwnProfileEditView {accountId:string;userId:string|null;accountLabel:string;profile:OwnProfileFields|null;context:string|null;canEdit:boolean}
export interface OwnProfileReview {accountId:string;userId:string;accountLabel:string;before:OwnProfileFields;after:OwnProfileFields;changedFields:OwnProfileField[];context:string}
export interface OwnProfileReceipt {attempt:string;accountId:string;userId:string;status:"pending"|"acknowledged"|"refused"|"unknown"}

export interface LookupContact {
  userId:string;displayName:string|null;firstName:string|null;lastName:string|null;username:string|null;phone:string|null;
  isContact:boolean|null;isBot:boolean|null;isDeleted:boolean|null;isVerified:boolean|null;isPremium:boolean|null;
}
export interface LookupConversation {chatId:string;kind:"group"|"channel";title:string|null;username:string|null;isForum:boolean|null}
export interface LookupView {photoContext:string|null;accountId:string;contact:LookupContact|null;conversation:LookupConversation|null;contactContext:string|null;botContext?:string|null}
export type BotCommandSource={kind:"sender";thread:ThreadKey;selection:ReplySelection;scope:"private"|"conversation"}|{kind:"lookup";accountId:string;botContext:string};
export interface BotCommandsView {accountId:string;scope:"private"|"conversation";sourceChatId:string|null;commands:{command:string;description:string}[]}
export type ReplyPreview=Omit<PinnedPreview,"cachedContext">;
export interface MessageRepliesView {source:ThreadKey;sourceMessageId:string;threadChatId:string;items:ReplyPreview[];nextCursor:string|null;commentContext?:string}
export interface ChannelCommentRequest {thread:ThreadKey;selection:ReplySelection;context:string;text:string;entities?:TextEntity[]}
export interface ChannelCommentReceipt {source:ThreadKey;sourceMessageId:string;threadChatId:string;item:ReplyPreview}
export interface MessageReadersView {source:ThreadKey;sourceMessageId:string;users:{userId:string;name:string|null;at:Millis|null}[]}
export interface MessageTranscriptionView {source:ThreadKey;sourceMessageId:string;text:string;pending:boolean}
export interface InlineCallbackButton {row:number;column:number;label:string;revision:string}
export interface BotButtonView {source:ThreadKey;sourceMessageId:string;text:string|null;url:string|null}
export interface MessageTranslationView {source:ThreadKey;sourceMessageId:string;toLanguage:string;text:string;entities:TextEntity[];fromLanguage:string|null}
export type StickerSource="recent"|"favorites";
export interface StickerChoice {stickerId:string;emoji:string|null;format:"static"|"animated"|"video";width:number|null;height:number|null}
export interface StickerChoicesView {accountId:string;source:StickerSource;items:StickerChoice[];coverage:"prefix";actionContext:string|null;previewContext:string|null;clipContext:string|null;sendContext:string|null;choicePackContext:string|null}
export interface StickerPackSummary {packId:string;title:string;shortName:string|null;count:string|null;installed:boolean|null}
export interface InstalledStickerPacks {accountId:string;items:StickerPackSummary[];coverage:"prefix";packContext:string|null}
export interface StickerPackSearch {accountId:string;query:string;items:StickerPackSummary[];coverage:"prefix";packContext:string|null}
export interface StickerPackChoices {accountId:string;pack:StickerPackSummary;items:StickerChoice[];coverage:"prefix";actionContext:null;previewContext:string|null;clipContext:string|null;sendContext:string|null;managementContext:string|null}
export interface PastStickerReceipt {sendId:string;thread:ThreadKey;destinationTitle:string|null;status:Exclude<StickerSendReceipt["status"],"pending">;messageId:string|null;errorCode:StickerSendReceipt["errorCode"];createdAt:Millis;updatedAt:Millis}
export interface PastStickerReceiptPage {accountId:string;source:"cachedJournal";historicalOnly:true;items:PastStickerReceipt[];nextCursor:string|null}
export interface StickerSendTarget {thread:ThreadKey;replyTo:ReplySelection|null}
export interface StickerSendIntent extends StickerSendTarget {stickerId:string;sendContext:string;requestKey:string}
export interface StickerSendReceipt {requestKey:string;status:"pending"|"queued"|"sending"|"sent"|"refused"|"unknown";sendId:string|null;messageId:string|null;errorCode:null|"conflict"|"unavailable"|"unsupported"|"invalidResult"|"outcomeUnknown"}
export type ContactFieldIntent={kind:"preserve"}|{kind:"set";value:string};
export type ContactFields={firstName:ContactFieldIntent;lastName:ContactFieldIntent;phone:ContactFieldIntent};
export type ContactChange={kind:"add"|"edit";fields:ContactFields}|{kind:"remove"};
export interface SessionSummary {
  sessionId:string;device:string;platform:string;app:string;ip:string|null;country:string|null;location:string|null;
  createdAt:string|null;activeAt:string|null;current:boolean;official:boolean|null;
}
export interface AccountSessionsView {accountId:string;items:SessionSummary[];sessionContext:string|null}
export type PrivacyValue = "everybody" | "contacts" | "nobody";
export interface AccountPrivacyRule {key:string;label:string;value:PrivacyValue;choices:PrivacyValue[]}
export interface AccountPrivacyView {accountId:string;rules:AccountPrivacyRule[]}
export interface AccountTwoFactorView {accountId:string;enabled:boolean;hint:string|null;hasRecoveryEmail:boolean|null;limit:"passport"|"pendingEmail"|"algorithm"|null}
export interface GhostModeView {enabled:boolean;limitedPlatforms:string[];deliveryIncomplete:boolean}
export interface CachedMediaDescriptor {historyGeneration?:string|null;sessionId:string;kind:"image"|"audio"|"video"|"animation";mime:string;byteLength:string}
export interface CachedMediaSource {readonly url:string;dispose():void}
export interface CommonChatSummary {chatId:string;kind:"group"|"channel";title:string|null;username:string|null;isForum:boolean|null}
export interface CommonChatsView {accountId:string;userId:string;items:CommonChatSummary[];coverage:"prefix";limit:number}
export interface BlockedUserSummary {userId:string;displayName:string|null;firstName:string|null;lastName:string|null;username:string|null;isDeleted:boolean|null;isBot:boolean|null}
export interface BlockedUsersPage {accountId:string;items:BlockedUserSummary[];nextCursor:string|null;userContext:string|null}

export type MediaSearchKind = "photo" | "video" | "music" | "voice" | "document" | "link" | "gif" | "round";
export interface MediaSearchPage extends PinnedPage { kind: MediaSearchKind; query: string | null }

export type MemberFilter = "all" | "admins" | "banned" | "restricted" | "bots";
export interface MemberPreview {
  userId: string; role: "owner" | "admin" | "member" | "restricted" | "banned" | "left";
  displayName: string | null; firstName: string | null; lastName: string | null; username: string | null;
  isBot: boolean | null; isContact: boolean | null; rank: string | null; joinedAt: Millis | null;
}
export interface MemberPage { thread: ThreadKey; filter: MemberFilter; items: MemberPreview[]; nextCursor: string | null; total: string | null }

export type TopicSource = "cache" | "remote";
export interface TopicSummary {
  thread: ThreadKey; title: string; iconEmoji: string | null; iconCustomEmojiId: string | null; iconColor: number | null;
  isGeneral: boolean; pinned: boolean; closed: boolean; hidden: boolean;
  unreadCount: string; unreadMentions: string; unreadReactions: string;
  lastMessageAt: Millis | null; lastMessagePreview: string | null;
}
export interface TopicPage { thread: ThreadKey; source: TopicSource; items: TopicSummary[]; nextCursor: string | null; actionContext?: string | null }
export type TopicPatch = { title: string; closed?: never; hidden?: never } | { closed: boolean; title?: never; hidden?: never }
  | { hidden: boolean; title?: never; closed?: never };

export interface ReplyOwnerContext { accountId: string; sessionId: string; contextToken: string }
export interface MentionSelection { offset: number; length: number; userId: string }
export interface ReplySelection { messageId: string; rowKey: string; ownerContext: ReplyOwnerContext }

export type HistoryWindow =
  | { kind: "latest" }
  | { kind: "refresh" }
  | { kind: "older"; before: string | null }
  | { kind: "newer"; after: string };

export interface OutboxItem {
  kind: "sendText" | "sendFile";
  doneBytes: string | null;
  totalBytes: string | null;
  id: string;
  thread: ThreadKey;
  echoRowKey: string | null;
  state: "queued" | "sending" | "sent" | "failed" | "cancelled";
  nextAttemptAt: Millis | null;
  outcomeUnknown: boolean;
  retryAllowed?: false;
  scheduleAt?: string;
  scheduledMessageId?: string;
}

export interface SearchHit {
  thread: ThreadKey;
  messageId: string;
  sentAt: Millis;
  snippet: string;
  snippetHighlights: Utf16Span[];
}
export interface SearchPage {
  historyGeneration?:string|null;
  hits: SearchHit[];
  nextOffset: number | null;
  context?: string | null;
  invalidFilters?: string[];
}
export interface SearchRequest extends InThread {
  query: string; offset: number; limit: number; utcOffsetMinutes: number;
  context?: string | null;
}
export type SearchSessionRequest = SearchRequest & { context: string | null; limit: 32 };
export interface GlobalSearchRequest {
  accountId: string | null;
  query: string;
  offset: number;
  utcOffsetMinutes: number;
}
export interface GlobalSearchHit extends SearchHit {
  chatTitle: string | null;
}
export interface GlobalSearchPage {
  accountId: string | null;
  offset: number;
  nextOffset: number | null;
  context: string | null;
  hits: GlobalSearchHit[];
  invalidFilters: string[];
}

export interface AccountSettings {
  values: JsonObject;
  secretsSet: string[];
}

export interface AuthStep {
  flow: string;
  stepId: string;
  kind: string;
  title: string | null;
  hint: string | null;
  placeholder: string | null;
  data: string | null;
  expiresAt: Millis | null;
  error: string | null;
  minLength: number | null;
  maxLength: number | null;
  canResend: boolean;
}

export type CoreChange =
  | { kind: "appLockChanged" }
  | { kind: "storageUnavailable" }
  | { kind: "reset" }
  | { kind: "inventory" }
  | { kind: "account"; accountId: string }
  | { kind: "topics"; accountId: string; chatId: string }
  | { kind: "folders"; accountId: string }
  | { kind: "historyClear";accountId:string;chatId:string }
  | { kind: "incomingReadTarget"; thread: ThreadKey; messageId: string; rowKey: string; readScopeRevision: string }
  | ({ kind: "composerDraft" } & ThreadKey)
  | import("./chatActivity").ChatActivityChange
  | { kind: "accountActivityReset"; accountId: string }
  | { kind: "localActivityChanged"; accountId: string; userId: string }
  | { kind: "accountVoiceCaptureReset"; accountId: string }
  | { kind: "chatInvalidated";accountId:string;chatId:string }
  | { kind: "chatNotificationModeChanged"; accountId: string; chatId: string }
  | { kind: "chatWallpaperChanged"; accountId: string; chatId: string }
  | {kind:"pinnedOrderInvalidated";accountId:string}
  | {kind:"folderRulesInvalidated";accountId:string}
  | {kind:"accountSignOutInvalidated";accountId:string}
  | { kind: "accountSignOutStarted"; accountId: string }
  | { kind: "profileInvalidated";accountId:string;userId:string }
  | { kind: "preferences" }
  | { kind: "cacheStorage" }
  | { kind: "relationshipCategories" }
  | { kind: "localFolders" }
  | { kind: "ghostMode" };

export interface CoreFailure {
  code: "invalid_request" | "not_found" | "unsupported" | "conflict"
    | "unavailable" | "internal";
  message: string;
  outcomeUnknown?: boolean;
  retrySafe?: false;
  reason?: "storageUnavailable" | "appLocked";
  groupJoin?: {version:1;outcome:"not_performed";basis:"not_dispatched"|"telegram_rejected";retrySafe:false};
  groupCreate?: {version:1;outcome:"not_created";basis:"not_dispatched"|"telegram_rejected";retrySafe:false};
  groupPhotoUpload?: {version:1;phase:"before_remote"|"upload_only";finalDispatched:false;retrySafe:false};
}

export type CacheCategory = "thumbnails" | "downloads" | "profilePhotos";
export interface CacheUsage {
  thumbnailsBytes: string;
  downloadsBytes: string;
  profilePhotosBytes: string;
  totalBytes: string;
  folders: { accountId: string; name: string }[];
  remaining: number;
}

type Account = { accountId: string };
type InThread = { thread: ThreadKey };
type OutboxTarget = InThread & { id: string };
type AuthFlow = Account & { flow: string };

export type ChatFlag = "pinned" | "markedUnread" | "archived";
export type SetChatFlagParams = InThread & { sessionId: string; contextToken: string } & (
  | { flag: ChatFlag; value: boolean; muteUntil?: never }
  | { flag: "muted"; value: true; muteUntil: Millis }
  | { flag: "muted"; value: false; muteUntil?: null }
);
export interface ChatFlagContext extends InThread {
  sessionId: string;
  contextToken: string | null;
  pinned: boolean | null;
  markedUnread: boolean | null;
  archived: boolean | null;
  muted: boolean | null;
  muteUntil: Millis | null;
  muteState: "unknown" | "inherited" | "explicit";
  autoDeleteSeconds: number | null;
  canSetMute: boolean;
  canSetAutoDelete: boolean;
}

export interface AppLockState { configured:boolean; locked:boolean; idleSeconds:number; retryAfterMs:number }
export interface CoreOperations {
  listLocalFolders(params: Record<string, never>): Promise<LocalFoldersView>;
  saveLocalFolders(params: {revision: string; folders: LocalFolderEdit[]}): Promise<LocalFoldersView>;
  listLocalFolderChats(params: {folderId: string; query: string; cursor: string | null}): Promise<LocalFolderPage>;
  getLocalFolderMembership(params: InThread): Promise<LocalFolderMembershipView>;
  setLocalFolderMembership(params: InThread & {folderId: string; revision: string; member: boolean}): Promise<LocalFolderMembershipView>;
  listRelationshipCategories(params: Record<string, never>): Promise<RelationshipCategories>;
  saveRelationshipCategories(params: SaveRelationshipCategories): Promise<RelationshipCategories>;
  listPersonCategories(params: CategoryTarget): Promise<PersonCategories>;
  setPersonCategories(params: SetPersonCategories): Promise<PersonCategories>;
  listRelationshipChats(params: RelationshipChats): Promise<ChatSummary[]>;
  getAppLock(params:Record<string,never>):Promise<AppLockState>;
  lockApp(params:Record<string,never>):Promise<AppLockState>;
  appLockActivity(params:Record<string,never>):Promise<AppLockState>;
  unlockApp(params:{passcode:string}):Promise<AppLockState>;
  configureAppLock(params:{existingPasscode:string|null;passcode:string|null;idleSeconds:number}):Promise<AppLockState>;
  reviewAccountSignOut(params:{accountId:string}):Promise<AccountSignOutView>;
  discardAccountSignOut(params:{accountId:string;context:string}):Promise<null>;
  signOutAccount(params:{accountId:string;context:string}):Promise<AccountSignOutReceipt>;
  accountSignOutStatus(params:{attempt:string}):Promise<AccountSignOutReceipt>;
  reviewFolderRules(params:{accountId:string;folderId:string}):Promise<FolderRulesView>;
  discardFolderRules(params:{accountId:string;context:string}):Promise<null>;
  setChatFolderRules(params:{accountId:string;context:string;changes:FolderRuleChanges}):Promise<FolderRulesReceipt>;
  folderRulesStatus(params:{attempt:string}):Promise<FolderRulesReceipt>;
  reviewPinnedOrder(params:{accountId:string}):Promise<PinnedOrderView>;
  discardPinnedOrder(params:{accountId:string;context:string}):Promise<null>;
  reorderPinnedChats(params:{accountId:string;context:string;itemIds:string[]}):Promise<PinnedOrderReceipt>;
  pinnedOrderStatus(params:{attempt:string}):Promise<PinnedOrderReceipt>;
  readOwnProfileEdit(params:{accountId:string}):Promise<OwnProfileEditView>;
  reviewOwnProfileUpdate(params:{accountId:string;context:string;change:OwnProfileChange}):Promise<OwnProfileReview>;
  updateOwnProfile(params:{accountId:string;context:string}):Promise<OwnProfileReceipt>;
  ownProfileUpdateStatus(params:{attempt:string}):Promise<OwnProfileReceipt>;
  discardOwnProfileUpdate(params:{accountId:string;context:string}):Promise<null>;
  reviewChatLeave(params:InThread):Promise<ChatLeaveReview>;
  discardChatLeave(params:InThread&{context:string}):Promise<null>;
  leaveChat(params:InThread&{context:string}):Promise<ChatLeaveReceipt>;
  chatLeaveStatus(params:{attempt:string}):Promise<ChatLeaveReceipt>;
  reviewClearHistory(params:InThread):Promise<ClearHistoryReview>;
  clearHistory(params:InThread&{context:string}):Promise<ClearHistoryReceipt>;
  clearHistoryStatus(params:{attempt:string}):Promise<ClearHistoryReceipt>;
  getAppPreferences(params: Record<string, never>): Promise<PreferencesView>;
  getLocalActivity(params: { thread: ThreadKey }): Promise<LocalActivityView | null>;
  clearLocalActivity(params: ClearLocalActivity): Promise<null>;
  getCacheUsage(params: Record<string, never>): Promise<CacheUsage>;
  clearMediaCache(params: { category: CacheCategory }): Promise<CacheUsage>;
  getDownloadDestination(params: Record<string, never>): Promise<DownloadDestination>;
  chooseDownloadFolder(params: Record<string, never>): Promise<DownloadDestination>;
  clearDownloadFolder(params: Record<string, never>): Promise<DownloadDestination>;
  setAskDownloadPath(params: { enabled: boolean }): Promise<DownloadDestination>;
  saveAppPreferences(params: { expectedRevision: string; preferences: AppPreferences }): Promise<PreferencesView>;
  readGroupInviteChoices(params:InThread):Promise<GroupInviteChoices>;
  readGroupJoinRequests(params:InThread&{limit:32;cursor:string|null}):Promise<GroupJoinRequestsPage>;
  checkGroupJoinRequest(params:InThread&{userId:string;selectionContext:string}):Promise<GroupJoinRequestView>;
  answerGroupJoinRequest(params:InThread&{userId:string;context:string;approve:boolean}):Promise<null>;
  readGroupMemberAdmin(params:InThread&{userId:string}):Promise<GroupMemberAdminView>;
  setGroupMemberAdmin(params:InThread&{context:string;userId:string;admin:boolean;rights:AdminRights|null}):Promise<null>;
  readGroupMemberBan(params:InThread&{userId:string}):Promise<GroupMemberBanView>;
  setGroupMemberBan(params:InThread&{context:string;userId:string;banned:boolean}):Promise<null>;
  readGroupMemberInvite(params:InThread&{choiceContext:string;userId:string}):Promise<GroupMemberInviteView>;
  inviteGroupMember(params:InThread&{context:string;userId:string}):Promise<{added:boolean}>;
  readGroupPermissions(params:InThread):Promise<GroupPermissionsView>;
  setGroupPermissions(params:InThread&{context:string;permissions:Partial<GroupPermissions>}):Promise<null>;
  readGroupInviteLink(params:InThread):Promise<GroupInviteLinkView>;
  useGroupInviteLink(params:InThread&{context:string;revoke:boolean}):Promise<{link:string}>;
  reviewGroupJoin(params:Account&{link:string}):Promise<GroupJoinReview>;
  joinGroupByLink(params:Account&{context:string}):Promise<{thread:ThreadKey;openContext:string}|{approvalRequested:true}>;
  openJoinedGroup(params:Account&{openContext:string}):Promise<{thread:ThreadKey}>;
  readGroupCreateChoices(params:Account):Promise<GroupCreateChoices>;
  reviewGroupCreate(params:Account&{choiceContext:string;userId:string;title:string}):Promise<GroupCreateReview>;
  createGroup(params:Account&{context:string}):Promise<{thread:ThreadKey;openContext:string}>;
  openCreatedGroup(params:Account&{openContext:string}):Promise<{thread:ThreadKey}>;
  startGroupPhotoSelection(params:InThread&{requestKey:string}):Promise<PhotoSelection>;
  getGroupPhotoSelection(params:InThread&{requestKey:string}):Promise<PhotoSelection|null>;
  cancelGroupPhotoSelection(params:InThread&{selection:string}):Promise<PhotoSelection>;
  discardGroupPhotoSelection(params:InThread&{selection:string}):Promise<PhotoSelection>;
  readGroupPhotoSelection(params:InThread&{selection:string;offset:number;length:number}):Promise<PhotoSelectionChunk>;
  previewGroupPhotoUpload(params:InThread&{selection:string}):Promise<GroupPhotoUploadView>;
  uploadGroupPhoto(params:InThread&{selection:string;context:string}):Promise<null>;
  readGroupPhoto(params:InThread):Promise<GroupPhotoView>;
  removeGroupPhoto(params:InThread&{context:string}):Promise<null>;
  readGroupSlowMode(params:InThread):Promise<GroupSlowModeView>;
  setGroupSlowMode(params:InThread&{context:string;seconds:number}):Promise<null>;
  readGroupMetadata(params:InThread):Promise<GroupMetadataView>;
  setGroupTitle(params:InThread & {context:string;title:string}):Promise<null>;
  setGroupAbout(params:InThread & {context:string;about:string}):Promise<null>;
  getChatWallpaper(params: { thread: WallpaperThread }): Promise<ChatWallpaperView>;
  setChatWallpaper(params: ChatWallpaperChoice & { preset: WallpaperPreset | null }): Promise<ChatWallpaperView>;
  chooseChatWallpaper(params: ChatWallpaperChoice): Promise<ChatWallpaperView | null>;
  getChatNotificationMode(params: { thread: NotificationThread }): Promise<NotificationModeView>;
  setChatNotificationMode(params: SetChatNotificationMode): Promise<NotificationModeView>;
  getChatNotificationSound(params: { thread: NotificationThread }): Promise<NotificationSoundView>;
  chooseChatNotificationSound(params: SetChatNotificationSound): Promise<NotificationSoundView | null>;
  resetChatNotificationSound(params: SetChatNotificationSound): Promise<NotificationSoundView>;
  listChatNotificationExceptions(params: NotificationExceptionsParams): Promise<NotificationExceptionsPage>;
  refreshChatFlags(params: InThread): Promise<ChatFlagContext>;
  setChatFlag(params: SetChatFlagParams): Promise<null>;
  setChatAutoDelete(params: InThread & { sessionId: string; contextToken: string; seconds: number }): Promise<null>;
  openProfilePhoto(params:Account & {photoContext:string}):Promise<ProfilePhotoView>;
  getOwnProfile(params: Account): Promise<ProfileView>;
  getSenderProfile(params: InThread & { selection: ReplySelection }): Promise<ProfileView>;
  getMentionProfile(params: InThread & { selection: ReplySelection; mention: MentionSelection }): Promise<ProfileView>;
  listCommonChats(params: Account & {userContext:string;limit:number}):Promise<CommonChatsView>;
  listProfileStories(params: Account & {userContext:string}):Promise<ProfileStoriesView>;
  openProfileStory(params: Account & {userContext:string;storyId:string}):Promise<CachedMediaDescriptor>;
  listBlockedUsers(params: Account & {limit:number;cursor:string|null}):Promise<BlockedUsersPage>;
  setUserBlocked(params: Account & {userId:string;userContext:string;blocked:boolean}):Promise<null>;
  lookupUsername(params:Account & {username:string}):Promise<LookupView>;
  lookupPhone(params:Account & {phone:string}):Promise<LookupView>;
  setContact(params:Account & {userId:string;contactContext:string;change:ContactChange}):Promise<null>;
  listAccountSessions(params:Account):Promise<AccountSessionsView>;
  getAccountPrivacy(params:Account):Promise<AccountPrivacyView>;
  setAccountPrivacy(params:Account & {key:string;value:PrivacyValue}):Promise<null>;
  getAccountTwoFactor(params:Account):Promise<AccountTwoFactorView>;
  setAccountTwoFactor(params:Account & {currentPassword:string|null;newPassword:string|null;hint:string|null;email:string|null}):Promise<null>;
  getGhostMode(params:Record<string,never>):Promise<GhostModeView>;
  setGhostMode(params:{enabled:boolean}):Promise<GhostModeView>;
  terminateAccountSessions(params:Account & {sessionContext:string;sessionId:string|null}):Promise<null>;
  listBotCommands(params:{source:BotCommandSource}):Promise<BotCommandsView>;
  listMessageReplies(params:InThread & {selection:ReplySelection;limit:32;cursor:string|null}):Promise<MessageRepliesView>;
  sendChannelComment(params: ChannelCommentRequest): Promise<ChannelCommentReceipt>;
  reviewMessageForward(params:ForwardReviewRequest):Promise<ForwardReview>;
  forwardMessage(params:InThread & {context:string; targetChatId:string}):Promise<null>;
  forwardMessageToChats(params: ForwardBatchRequest): Promise<ForwardBatchResult>;
  listMessageReaders(params:InThread & {selection:ReplySelection}):Promise<MessageReadersView>;
  listMessageEditHistory(params:InThread & {selection:ReplySelection;before:string|null}):Promise<MessageEditHistoryPage>;
  translateMessage(params:InThread & {selection:ReplySelection;toLanguage:string}):Promise<MessageTranslationView>;
  transcribeMessage(params:InThread & {selection:ReplySelection}):Promise<MessageTranscriptionView>;
  pressBotButton(params:InThread & {selection:ReplySelection;button:Omit<InlineCallbackButton,"label">}):Promise<BotButtonView>;
  listStickerChoices(params:Account & {source:StickerSource;sendTarget?:StickerSendTarget}):Promise<StickerChoicesView>;
  getStickerChoicePack(params:Account & {stickerId:string;choicePackContext:string;sendTarget?:StickerSendTarget}):Promise<StickerPackChoices|null>;
  setStickerPackInstalled(params:Account & {packId:string;managementContext:string;installed:boolean}):Promise<null>;
  searchStickerPacks(params:Account & {query:string}):Promise<StickerPackSearch>;
  listInstalledStickerPacks(params:Account):Promise<InstalledStickerPacks>;
  getStickerPackChoices(params:Account & {packId:string;packContext:string;sendTarget?:StickerSendTarget}):Promise<StickerPackChoices>;
  listStickerSendReceipts(params:Account & {limit:32;cursor:string|null}):Promise<PastStickerReceiptPage>;
  enqueueSticker(params:StickerSendIntent):Promise<StickerSendReceipt>;
  getStickerAdmission(params:StickerSendIntent):Promise<StickerSendReceipt>;
  openStickerClip(params:Account & {stickerId:string;clipContext:string}):Promise<CachedMediaDescriptor>;
  openStickerThumbnail(params:Account & {stickerId:string;previewContext:string}):Promise<CachedMediaDescriptor>;
  listSavedGifs(params:Account):Promise<SavedGifs>;
  listThreadGifs(params:InThread):Promise<SavedGifs>;
  searchGifs(params:GifSearch):Promise<GifSearchPage>;
  sendGif(params:GifSend):Promise<{messageId:string}>;
  listEmojiPacks(params:Account):Promise<EmojiPackList>;
  openEmojiPack(params:Account & {context:string;packId:string}):Promise<EmojiPackView>;
  openEmojiMedia(params:Account & {source:EmojiSource}):Promise<CachedMediaDescriptor>;
  openSavedGif(params:SavedGifSelection):Promise<CachedMediaDescriptor>;
  setStickerFavorite(params:Account & {stickerId:string;actionContext:string;favorite:boolean}):Promise<null>;
  inventory(params: Record<string, never>): Promise<Inventory>;
  listChats(params: Account & { archived: boolean | null }): Promise<ChatSummary[]>;
  listChatFolders(params:Account):Promise<FolderCacheView>;
  readFolderManagement(params:Account & {query:string}):Promise<FolderManagementView>;
  createChatFolder(params:Account & {context:string;title:string;chatChoiceIds:string[]}):Promise<null>;
  renameChatFolder(params:Account & {folderId:string;context:string;title:string}):Promise<null>;
  deleteChatFolder(params:Account & {folderId:string;context:string}):Promise<null>;
  setChatFolderChats(params:Account & {folderId:string;context:string;addChoiceIds:string[];removeMemberIds:string[]}):Promise<null>;
  setMaxChatFolderRules(params:Account & {folderId:string;context:string;rules:MaxFolderRules}):Promise<null>;
  refreshChatFolders(params:Account & {context:string}):Promise<FolderCacheView>;
  listFolderChats(params:Account & {folderId:string;context:string;query:string}):Promise<FolderChatsView>;
  history(params: InThread & { window: HistoryWindow; limit: number }): Promise<HistoryPage>;
  sampleHistoryBefore(params: InThread & { beforeAt: string }): Promise<HistorySample>;
  openCachedMessage(params: InThread & { messageId: string; limit: number; context?: string | null }): Promise<HistoryPage>;
  openServicePin(params: InThread & { selection: ReplySelection; historyGeneration: string; targetMessageId: string; limit: number }): Promise<HistoryPage>;
  markConversationRead(params: ConversationRead): Promise<null>;
  listUnreadAttention(params: UnreadAttentionScope): Promise<UnreadAttentionList>;
  openUnreadAttention(params: UnreadAttentionScope & { reviewId: string; messageId: string; limit: number }): Promise<HistoryPage>;
  markUnreadAttentionRead(params: UnreadAttentionScope & { reviewId: string; messageIds: string[] }): Promise<null>;
  openCachedMedia(params:InThread&{selection:ReplySelection;attachmentId?:string;galleryFingerprint?:string}):Promise<CachedMediaDescriptor>;
  openChatAvatar(params:InThread):Promise<CachedMediaDescriptor|null>;
  openChatThumbnail(params: InThread & { thumbnail: import("./chatThumbnails").ChatThumbnail }): Promise<CachedMediaDescriptor | null>;
  closeCachedMedia(params:{sessionId:string}):Promise<null>;
  listChatTopics(params: InThread & { source: TopicSource; limit: number; cursor: string | null }): Promise<TopicPage>;
  getChatTopic(params: InThread): Promise<TopicSummary>;
  createChatTopic(params: InThread & { title: string; iconColor: number; actionContext: string }): Promise<TopicSummary>;
  editChatTopic(params: InThread & { patch: TopicPatch; actionContext: string }): Promise<TopicSummary>;
  pinChatTopic(params: InThread & { pinned: boolean; actionContext: string }): Promise<TopicSummary>;
  listChatMembers(params: InThread & { filter: MemberFilter; limit: number; cursor: string | null }): Promise<MemberPage>;
  searchMedia(params: InThread & { kind: MediaSearchKind; query: string | null; limit: number; cursor: string | null }): Promise<MediaSearchPage>;
  listScheduledMessages(params: InThread): Promise<ScheduledMessagesView>;
  editScheduledMessage(params: InThread & { selection: ScheduledSelection; text: string | null; scheduleAt: string | null }): Promise<null>;
  deleteScheduledMessage(params: InThread & { selection: ScheduledSelection }): Promise<null>;
  sendScheduledMessageNow(params: InThread & { selection: ScheduledSelection }): Promise<null>;
  listPinnedMessages(params: InThread & { limit: number; cursor: string | null }): Promise<PinnedPage>;
  fillGap(params: InThread & { gapId: string }): Promise<{ closed: boolean }>;
  enqueueText(params: InThread & { text: string; entities?: TextEntity[]; replyTo?: ReplySelection | null; silent?: true; scheduleAt?: string }): Promise<OutboxItem>;
  getComposerDraft(params: InThread): Promise<import("./composerDraft").ComposerDraftView>;
  saveComposerDraft(params: InThread & { expectedRevision: string; edit: import("./composerDraft").ComposerDraftEdit }): Promise<import("./composerDraft").ComposerDraftView>;
  syncComposerDraft(params: InThread & { expectedRevision: string }): Promise<null>;
  editText(params: InThread & { messageId: string; text: string; entities: TextEntity[]; caption?: boolean }): Promise<null>;
  deleteMessages(params: InThread & { messageIds: string[]; revoke: boolean }): Promise<null>;
  pinMessage(params: InThread & { messageId: string; silent: boolean }): Promise<null>;
  unpinMessage(params: InThread & { messageId: string }): Promise<null>;
  createPoll(params: InThread & { question: string; options: string[]; settings?: {
    anonymous: boolean; multiple: boolean; quiz: {correctOption: number; solution: string | null} | null;
  } }): Promise<null>;
  votePoll(params: InThread & { messageId: string; optionIds: string[] }): Promise<PollResult>;
  closePoll(params: InThread & { messageId: string }): Promise<PollResult>;
  refreshPoll(params: InThread & { messageId: string }): Promise<PollResult>;
  getPaidReactionBalance(params:InThread & {messageId:string}):Promise<{balance:string;currency:"XTR"}>;
  refreshMessagePaidReaction(params:InThread & {messageId:string;count:string;anonymous:boolean}):Promise<PaidReactionReview>;
  sendMessagePaidReaction(params:InThread & {messageId:string;sessionId:string;confirmationToken:string;count:string;anonymous:boolean}):Promise<PaidReactionReceipt>;
  openMessageReactionEffect(params:InThread & {messageId:string;sessionId:string;contextToken:string;key:OrdinaryReactionKey}):Promise<CachedMediaDescriptor>;
  refreshMessageReactions(params: InThread & { messageId: string }): Promise<ReactionContext>;
  setMessageReactions(params: InThread & { messageId: string; sessionId: string; contextToken: string;
    keys: OrdinaryReactionKey[] }): Promise<{ snapshot: ReactionSnapshot | null }>;
  listMessageReactors(params: InThread & { messageId: string; sessionId: string; contextToken: string;
    key: OrdinaryReactionKey | null; cursor: string | null }): Promise<{ items: ReactorItem[]; nextCursor: string | null }>;
  exportChat(params: InThread & {format:"html"|"json"}):Promise<{status:"saved";messageCount:number} | {status:"cancelled";messageCount:null}>;
  startMediaDownload(params: MediaStart): Promise<MediaJob>;
  startMediaSave(params: MediaStart): Promise<MediaJob>;
  listMediaJobs(params: InThread & { cursor: string | null; requestKey: string | null }): Promise<MediaJobPage>;
  cancelMediaJob(params: InThread & { sessionId: string; jobId: string }): Promise<MediaJob>;
  startFileSelection(params: InThread & { sessionId: string; requestKey: string }): Promise<FileStage>;
  beginFileImport(params: BeginFileImport): Promise<{ importId: string; nextOffset: "0" }>;
  appendFileImport(params: AppendFileImport): Promise<{ nextOffset: string }>;
  finishFileImport(params: FileImportTarget): Promise<FileStage>;
  cancelFileImport(params: FileImportTarget): Promise<null>;
  listFileStages(params: InThread & { requestKey: string | null; cursor: string | null }): Promise<FileStagePage>;
  cancelFileSelection(params: InThread & { sessionId: string; stageId: string }): Promise<FileStage>;
  enqueueFile(params: InThread & { sessionId: string; stageId: string; caption: string; asFile: boolean; spoiler: boolean; silent?: true; scheduleAt?: string; replyTo?: ReplySelection }): Promise<FileStage>;
  enqueueVoice(params: RecordingEnqueue): Promise<FileStage>;
  enqueueVideoNote(params: RecordingEnqueue): Promise<FileStage>;
  sendStagedAlbum(params: InThread & { sessionId: string; stageIds: string[]; caption: string; silent?: true; replyTo?: ReplySelection; scheduleAt?: string }): Promise<StagedAlbumReceipt>;
  listOutbox(params: InThread): Promise<OutboxItem[]>;
  cancelOutbox(params: OutboxTarget): Promise<OutboxItem>;
  retryOutbox(params: OutboxTarget): Promise<OutboxItem>;
  search(params: SearchRequest): Promise<SearchPage>;
  searchAll(params: GlobalSearchRequest): Promise<GlobalSearchPage>;
  addAccount(params: { pluginId: string; label: string | null; settings: JsonObject }): Promise<Account>;
  getSettings(params: Account): Promise<AccountSettings>;
  saveSettings(params: Account & { values: JsonObject }): Promise<null>;
  getAuthStep(params: Account): Promise<AuthStep | null>;
  beginAuth(params: Account & { method: string }): Promise<null>;
  submitAuth(params: AuthFlow & { stepId: string; value: string }): Promise<null>;
  cancelAuth(params: AuthFlow): Promise<null>;
}

type AccountControlMethods = "getAccountPrivacy" | "setAccountPrivacy" | "getAccountTwoFactor" | "setAccountTwoFactor" | "getGhostMode" | "setGhostMode";
export type MessageEditHistoryPage = {
  thread:ThreadKey;messageId:string;rowKey:string;currentText:string|null;currentTruncated:boolean;
  entries:{id:string;text:string|null;truncated:boolean;replacedAt:string}[];nextBefore:string|null;
};
export type ProfileStoriesView = {
  accountId:string; userId:string;
  items:{storyId:string;kind:"photo"|"video";caption:string|null;postedAt:number;expiresAt:number}[];
};
type OptionalOperation = DownloadDestinationMethod | "getCacheUsage" | "clearMediaCache" | LocalActivityMethod | LocalFolderMethod | "getMentionProfile" | "openChatThumbnail" | "openServicePin" | "sendChannelComment" | UnreadAttentionMethod | ChatNotificationMethod | ChatWallpaperMethod | FileImportMethod | "enqueueVoice" | "enqueueVideoNote" | RelationshipMethod | "markConversationRead" | "getComposerDraft" | "saveComposerDraft" | "syncComposerDraft" | "searchAll" | "listMessageEditHistory" | "sampleHistoryBefore" | "sendStagedAlbum" | "reviewMessageForward" | "forwardMessage" | "forwardMessageToChats" | "getAppLock" | "lockApp" | "appLockActivity" | "unlockApp" | "configureAppLock" | "getPaidReactionBalance" | "refreshMessagePaidReaction" | "sendMessagePaidReaction" | "openMessageReactionEffect" | AccountControlMethods | "exportChat" | "transcribeMessage" | "pressBotButton" | "listProfileStories" | "openProfileStory" | "openChatAvatar" | "listThreadGifs" | "searchGifs" | "sendGif" | "listEmojiPacks" | "openEmojiPack" | "openEmojiMedia" | "createPoll" | "setMaxChatFolderRules";
export interface CoreClient extends Omit<CoreOperations, OptionalOperation>,
  Partial<Pick<CoreOperations, OptionalOperation>>, Partial<NativeDatabaseBackup> {
  cachedMediaSource?(descriptor:CachedMediaDescriptor):Promise<CachedMediaSource>;
  copyCachedImage?(descriptor: CachedMediaDescriptor): Promise<void>;
  showCachedMediaFolder?(descriptor: CachedMediaDescriptor): Promise<void>;
  showAccountCacheFolder?(accountId: string): Promise<void>;
  nativeFileDrop?: NativeFileDrop;
  subscribe(onChange: (change: CoreChange) => void): Promise<() => void>;
  escapeToTray?(): Promise<void>;
  onNotificationOpen?(listener: (thread: ThreadKey, compose?: boolean) => void): Promise<() => void>;
}

export type CoreRequest = {
  [K in keyof CoreOperations]: { method: K; params: Parameters<CoreOperations[K]>[0] }
}[keyof CoreOperations];

export type CoreReply<K extends keyof CoreOperations> =
  | { ok: true; value: Awaited<ReturnType<CoreOperations[K]>> }
  | { ok: false; error: CoreFailure };

// The shell owns selection. Each pane reads its own views through the shared client.
export interface ChatListPaneProps {
  client: CoreClient;
  accountId: string | null;
  selectedThread: ThreadKey | null;
  onSelectChat: (chat: ChatSummary) => void;
}

export interface ThreadPaneProps {
  client: CoreClient;
  chat: ChatSummary | null;
  plugin?: PluginSummary | null;
  account?: AccountSummary | null;
  mediaAccess?: MediaAccess;
  focusedPage?: HistoryPage | null;
  batchForward?: boolean;
  unreadAttention?: boolean;
}

export type ComposerProps = ThreadPaneProps & { silentText?: boolean; importFile?: boolean; voiceUpload?: boolean; videoNoteUpload?: boolean; scheduleText?: boolean };
