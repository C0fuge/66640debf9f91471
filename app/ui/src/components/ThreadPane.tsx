import { ArrowLeft, AtSign, CheckCheck, ChevronRight, Ellipsis, Heart, MessageCircle, Search } from "lucide-react";
import { validHistoryGeneration } from "../core/clearHistory";
import { validChatThumbnail } from "../core/chatThumbnails";
import { cachedMediaByteLimit } from "../core/mediaSource";
import { validServiceAction } from "../core/serviceActions";
import { channelCommentCount } from "../core/channelComments";
import { chatActivityFor } from "../core/chatActivity";
import { ChatActivityLabel, useChatActivities } from "./ChatActivity";
import { ChatThumbnail } from "./ChatThumbnail";
import { forwardSelectionLimit, forwardSupported, type ForwardSource } from "../core/messageForward";
import { ForwardMessageDialog } from "./thread/ForwardMessageDialog";
import { ChatExportDialog } from "./ChatExportButton";
import { groupActionLedger } from "./groups/groupActionLedger";
import { GroupJoinRequestsPanel } from "./groups/GroupJoinRequestsPanel";
import { groupJoinRequestsAccess } from "./groups/groupJoinRequests";
import { EmojiPreview, emojiMediaAvailable } from "./accounts/EmojiMediaPanel";
import { AccountDialog } from "./accounts/AccountDialog";
import { emojiId, emojiSupported, type EmojiSource } from "../core/emojiMedia";
import { formatCommentCount, useLocale } from "../i18n";
import { hasGhostMode, ThreadGhostMode } from "../preferences/GhostModeControl";
import { useCallback, useEffect, useId, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type Ref, type RefObject } from "react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import type { AccountSummary, ChatSummary, CoreChange, CoreClient, HistoryItem, HistoryPage, MediaAccess, MentionSelection, Message, PluginSummary, ReplyOwnerContext, ReplySelection, ThreadKey, ThreadPaneProps, UnreadAttentionKind } from "../core";
import { draftFor, replySelection } from "./composer/drafts";
import { distinctItems, groupHistoryRows, historyKey, messageDate, pageSize, prependPage, unreadStart } from "./thread/history";
import { RichText } from "./thread/RichText";
import { serviceText } from "./thread/serviceText";
import { ChatAvatar } from "./thread/ChatAvatar";
import { watchLocalHistory } from "./thread/historySignal";
import { failureCode, failureText, threadId } from "./thread/shared";
import { useAccountReads } from "./thread/useAccountReads";
import { conversationReadSupport, latestConversationRead, validReadScopeToken, type ConversationRead } from "../core/conversationRead";
import { claimOpenRead, foreground, paintedReadTarget, regularConversation, visibleConversation, visibleReadTarget,
  watchOpenReadVisibility, watchReadForeground, watchReadModal, type AutomaticReadIntent } from "./thread/openRead";
import { unreadAttentionSupport } from "../core/unreadAttention";
import { unreadAttentionSession } from "./thread/unreadAttention";
import { actionSession, messageActions, outcomeUnknown, type MessageAction } from "./thread/actions";
import { MessageActionDialog, type ActionSelection } from "./thread/MessageActionDialog";
import { MessageActionMenu, type MessageMenuItem, type MessageMenuOrigin } from "./thread/MessageActionMenu";
import { MessageMenuReactions } from "./thread/MessageMenuReactions";
import { reactionPermissions } from "./thread/reactions";
import { AlbumAttachments, AttachmentSummary, attachmentRevealKey, MediaKindIcon } from "./thread/AttachmentSummary";
import { MessagePreview } from "../preferences/MessagePreview";
import { useStreamerMode } from "../preferences/PreferencesProvider";
import { EditHistoryPanel } from "./thread/EditHistoryPanel";
import { albumAttachments, selectAlbumAttachment } from "./thread/albumAttachments";
import { PollPanel, PollSummary, type PollSelection } from "./thread/PollCard";
import { MediaJobsPanel, type MediaSelection } from "./thread/MediaJobsPanel";
import { AttachmentActions } from "./thread/AttachmentActions";
import { ReactionPanel, ReactionSummary, reactionSummaryDetails, type ReactionSelection } from "./thread/ReactionPanel";
import { MembersPanel } from "./thread/MembersPanel";
import { SharedMediaPanel } from "./thread/SharedMediaPanel";
import { mediaKinds } from "./thread/sharedMedia";
import { ScheduledMessagesPanel } from "./thread/ScheduledMessagesPanel";
import { PinnedPanel } from "./thread/PinnedPanel";
import { CachedSearchPanel } from "./thread/CachedSearchPanel";
import { validCachedHistory } from "./thread/cachedSearch";
import { CachedMediaViewer, type CachedViewerAction } from "./thread/CachedMediaViewer";
import type { persistentAudio } from "./thread/persistentAudio";
import { cachedGalleryHistory,cachedMediaGallery,cachedMediaMessage,cachedMediaObserved,cachedMediaOwnerChanged,
  cachedMediaTarget,cachedMediaWork,type CachedMediaTarget } from "./thread/cachedMedia";
import { forgetMediaDownloads, mediaPermissions } from "./thread/mediaJobs";
import { previewNavigation } from "./thread/previewNavigation";
import { ProfileCard, profileAvailable } from "./profiles/ProfileCard";
import { LocalContactProfile, useContactActivityStatus, useLocalActivity } from "./profiles/LocalActivity";
import { senderSelection, type ProfileTarget } from "./profiles/profileRead";
import { MessageRepliesPanel } from "./thread/MessageRepliesPanel";
import { ReplyQuote } from "./thread/ReplyQuote";
import { MessageExtrasPanel } from "./thread/MessageExtrasPanel";
import { callbackButtons,messageExtraTarget,type MessageExtraTarget } from "./thread/messageExtras";
import { ChatWallpaperLayer } from "./ChatWallpaper";
import "./thread/attachment-media.css";
import "./thread.css";
import "./thread/message-content.css";

function deliveryLabel(value: string, render: (value: string) => string) {
  const labels: Record<string, string> = { sending: "Sending", sent: "Sent", delivered: "Delivered", read: "Read", failed: "Failed" };
  return Object.hasOwn(labels, value) ? render(labels[value]) : value;
}

function chatKind(kind: string, render: (value: string) => string) {
  switch (kind) {
    case "private": case "direct": case "dm": return render("Direct message");
    case "group": case "supergroup": return render("Group");
    case "channel": return render("Channel");
    default: return kind || render("Chat");
  }
}

type MessageEmoji = {source:Extract<EmojiSource,{kind:"message"}>; label:string};

function messageEmoji(thread: ThreadKey, message: Message, context: ReplyOwnerContext | null): MessageEmoji[] {
  const reply = replySelection({...thread,topicId:message.topicId}, message, context);
  if (!reply || !emojiId(reply.messageId) || !message.text || thread.topicId !== null && thread.topicId !== message.topicId) return [];
  const {messageId, rowKey, ownerContext} = reply;
  const seen = new Set<string>();
  const spoilers = message.entities.filter(entity => entity.type === "spoiler");
  return message.entities.flatMap(entity => {
    const id = entity.customEmojiId;
    if (entity.type !== "custom_emoji" || !emojiId(id) || seen.has(id) || entity.length < 1
      || spoilers.some(spoiler => entity.offset < spoiler.offset + spoiler.length && spoiler.offset < entity.offset + entity.length)) return [];
    const label = message.text!.slice(entity.offset, entity.offset + entity.length);
    if (!label || label.length > 64 || seen.size >= 16) return [];
    seen.add(id);
    return [{source:{kind:"message", thread, selection:{messageId,rowKey,ownerContext}, emojiId:id}, label}];
  });
}

function forwardSelectionKey(source: ForwardSource) {
  return JSON.stringify([threadId(source.thread), source.selection.rowKey, source.selection.messageId]);
}

function Bubble({ thread, message, quote, date, showSender, inlinePreview, client, plugin, account, mediaAccess, mediaCurrent, disabled, menuSuspended, select, selectPoll, selectMedia, selectReactions, ownerContext, profileOwnerContext, selectProfile, selectMentionProfile,selectReplies,channelComments,selectReaders,selectTranslation,selectTranscription,selectBotButton,selectViewer,viewerBusy,selectEmoji,selectForward,selectEditHistory,forwardSelections,toggleForwardSelection }: {
  quote?: ReactNode; thread: ThreadKey; message: Message; date: ReturnType<typeof messageDate>; showSender: boolean; inlinePreview?: ReactNode;
  client: CoreClient; plugin?: PluginSummary | null; account?: AccountSummary | null; disabled: boolean; menuSuspended: boolean;
  select: (action: ActionSelection) => void; selectPoll: (poll: PollSelection) => void;
  mediaAccess?: MediaAccess; mediaCurrent: () => boolean; selectMedia: (media: MediaSelection) => void;
  selectReactions: (selection: ReactionSelection) => void;
  ownerContext: ReplyOwnerContext | null; profileOwnerContext: ReplyOwnerContext | null;
  selectProfile?: (selection: ReplySelection) => void;
  selectMentionProfile?: (selection: ReplySelection, mention: MentionSelection) => void;
  selectReplies?: (selection: ReplySelection, comments: boolean) => void;
  channelComments?: boolean;
  selectReaders?: (target: MessageExtraTarget) => void;
  selectTranslation?: (target: MessageExtraTarget) => void;
  selectTranscription?: (target: MessageExtraTarget) => void;
  selectBotButton?: (target: MessageExtraTarget) => void;
  selectViewer:(target:CachedMediaTarget)=>void;viewerBusy:boolean;
  selectEmoji?: (selection:MessageEmoji) => void;
  selectForward?: (source: ForwardSource) => void;
  forwardSelections: readonly ForwardSource[];
  toggleForwardSelection?: (source: ForwardSource) => void;
  selectEditHistory?: (selection: ReplySelection) => void;
}) {
  const { t, renderNotice, locale } = useLocale();
  const streamerMode = useStreamerMode();
  const sender = message.direction === "out" ? t("You") : message.senderName;
  const profile = senderSelection(thread, message, profileOwnerContext);
  const forwardThread = {...thread, topicId: message.topicId};
  const forwarded = selectForward ? replySelection(forwardThread, message, profileOwnerContext) : null;
  const forwardSource = forwarded ? { thread: forwardThread, selection: {
    messageId: forwarded.messageId, rowKey: forwarded.rowKey, ownerContext: forwarded.ownerContext,
  } } : null;
  const forward = forwardSource && selectForward ? () => selectForward(forwardSource) : undefined;
  const selected = !!forwardSource && forwardSelections.some(source => forwardSelectionKey(source) === forwardSelectionKey(forwardSource));
  const readers=selectReaders?messageExtraTarget("readers",thread,message,profileOwnerContext):null;
  const translation=selectTranslation?messageExtraTarget("translation",thread,message,profileOwnerContext):null;
  const transcription=selectTranscription?messageExtraTarget("transcription",thread,message,profileOwnerContext):null;
  const buttons=selectBotButton&&profile&&!message.deleted?callbackButtons(message):[];
  const album = albumAttachments(message);
  const albumCount = message.attachmentCount;
  const hasAlbumCount = !message.attachment && typeof albumCount === "number" && Number.isSafeInteger(albumCount)
    && albumCount >= 2 && albumCount <= 1000;
  function savedMedia(attachmentId?: string) {
    return typeof client.cachedMediaSource === "function" && typeof client.openCachedMedia === "function" && typeof client.closeCachedMedia === "function"
      ? cachedMediaTarget(thread, message, profileOwnerContext, attachmentId) : null;
  }
  const previewTarget = inlinePreview && savedMedia();
  function attachmentActions(attachmentId?: string) {
    const viewer = savedMedia(attachmentId);
    return <AttachmentActions thread={thread} message={message} attachmentId={attachmentId} client={client} plugin={plugin}
      account={account} mediaAccess={mediaAccess} disabled={disabled} select={selectMedia} viewerBusy={viewerBusy} mediaCurrent={mediaCurrent}
      openSaved={viewer ? () => selectViewer(viewer) : undefined} />;
  }
  const reply = replySelection(thread, message, ownerContext);
  const draft = draftFor(client, thread);
  const comments = channelComments && message.topicId === null && channelCommentCount(message.commentCount) ? message.commentCount : null;
  const reaction = reactionSummaryDetails(client, plugin, message);
  const reactionThread = { ...thread, topicId: message.topicId };
  const openReactions = () => selectReactions({ thread: reactionThread, message });
  const actions = messageActions(client, plugin, message);
  const choose = (kind: ActionSelection["kind"]) => select({
    kind, message, deleteForMe: actions.deleteForMe, ...(kind === "edit" && actions.editCaption ? { caption: true } : {}),
  });
  const items: MessageMenuItem[] = [];
  if (reply) items.push({ label: t("Reply"), select: () => {
    const current = draft.snapshot();
    if (!current.pending && !current.uncertain && current.storage !== "loading") draft.update({ reply, error: null });
  } });
  if (forward) items.push({ label: t("Forward"), select: forward });
  if (forwardSource && toggleForwardSelection) items.push({
    label: t("Select for forwarding"), checked: selected,
    disabled: !selected && forwardSelections.length >= forwardSelectionLimit,
    select: () => toggleForwardSelection(forwardSource),
  });
  if (profile && selectProfile) items.push({ label: t("View user profile"), select: () => selectProfile(profile) });
  if (profile && selectReplies && comments === null) items.push({ label: t("Check replies"), select: () => selectReplies(profile, false) });
  if (reaction?.canOpen) items.push({ label: t("View/refresh reactions"), select: openReactions });
  if (readers && selectReaders) items.push({ label: t("Check readers"), select: () => selectReaders(readers) });
  if (translation && selectTranslation) items.push({ label: t("Translate message"), select: () => selectTranslation(translation) });
  if (transcription && selectTranscription) items.push({ label: t("Transcribe voice message"), select: () => selectTranscription(transcription) });
  if (actions.showEdit) items.push({ label: t(actions.editCaption ? "Edit caption" : "Edit"), disabled: !actions.edit, select: () => choose("edit") });
  if (message.isPinned ? actions.showUnpin : actions.showPin) items.push(message.isPinned
    ? { label: t("Unpin"), disabled: !actions.unpin, select: () => choose("unpin") }
    : { label: t("Pin"), disabled: !actions.pin, select: () => choose("pin") });
  if (actions.showDelete) items.push({ label: t("Delete"), destructive: true, disabled: !actions.delete, select: () => choose("delete") });

  const trigger = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const [menu, setMenu] = useState<MessageMenuOrigin | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const hasActions = items.length > 0;
  const permissions = menu !== null && reaction?.canOpen && reactionPermissions(client, plugin, account, reactionThread, message);
  const inlineReactions = permissions && permissions.set && permissions.refresh;
  // An explicit reaction refresh can invalidate the chat snapshot. Keep the
  // menu while it rereads history and disable other row actions during the read.
  const menuBlocked = menuSuspended || disabled && !inlineReactions;
  const menuOpen = hasActions && !menuBlocked && menu !== null;
  useEffect(() => {
    if (menuBlocked || !hasActions) closeMenu();
  }, [menuBlocked, hasActions, closeMenu]);

  return <article data-continuation={!showSender} className={'thread-bubble thread-bubble-' + message.direction} aria-label={sender || t("Incoming message")}
    onContextMenu={event => {
      if (!trigger.current || disabled || event.defaultPrevented || event.shiftKey) return;
      if (event.target instanceof Element) {
        const control = event.target.closest("button, a, summary, input, select, textarea, video, audio, [contenteditable]");
        if (control && control !== trigger.current) return;
      }
      const selection = window.getSelection();
      if (selection && !selection.isCollapsed && selection.containsNode(event.currentTarget, true)) return;
      event.preventDefault();
      setMenu({ anchor: trigger.current, pointer: event.button === 2 ? { x: event.clientX, y: event.clientY } : undefined });
    }}>
    {showSender && sender && <div className="thread-sender" dir="auto">{sender}</div>}
    {message.deleted ? <span className="thread-secondary">{t("Deleted message")}</span> : <>
      {quote}
      {previewTarget ? <button type="button" className="history-media-open" aria-label={t("Open saved media")}
        disabled={disabled || viewerBusy} onClick={() => selectViewer(previewTarget)}>{inlinePreview}</button> : inlinePreview}
      {album.length > 0 ? <AlbumAttachments thread={thread} message={message} items={album} actions={attachmentActions} />
      : hasAlbumCount ? <div className="thread-media">{t("{count} attachments", { count: albumCount })}</div>
      : <AttachmentSummary thread={thread} message={message}>{attachmentActions()}</AttachmentSummary>}
      <PollSummary thread={thread} message={message} disabled={disabled} select={selectPoll} />
      {message.text && <div className="thread-message-body" dir="auto">
        <MessagePreview><RichText text={message.text} entities={message.entities}
          openMention={profile && selectMentionProfile && !disabled && !streamerMode
            ? mention => selectMentionProfile(profile, mention) : undefined} /></MessagePreview>
      </div>}
      {!streamerMode && selectEmoji && messageEmoji(thread, message, profileOwnerContext).map(item =>
        <button key={item.source.emojiId} type="button" className="thread-attachment-action" disabled={disabled || viewerBusy}
          onClick={() => selectEmoji(item)}>{t("Preview custom emoji {emoji}", {emoji:item.label})}</button>)}
      {reaction?.cached && <ReactionSummary cached={reaction.cached} shown={reaction.shown}
        disabled={disabled} open={reaction.canOpen && reaction.shown.length > 0 ? openReactions : undefined} />}
      {!album.length && !hasAlbumCount && !message.mediaKind && !message.attachment && !message.poll && !message.text && !buttons.length && <span className="thread-secondary">{t("Empty message")}</span>}
    </>}
    {selectBotButton&&buttons.length>0&&<div className="thread-message-actions" aria-label={t("Inline bot buttons")}>
      {buttons.map(button=><button type="button" key={`${button.row}:${button.column}`} dir="auto" disabled={disabled} onClick={()=>{
        const target=messageExtraTarget("botButton",thread,message,profileOwnerContext,button);
        if(target)selectBotButton(target);
      }}>{button.label}</button>)}
    </div>}
    <footer className="thread-message-meta">
      {message.isPinned && !message.deleted && <span>{t("Pinned")}</span>}
      {message.edited && !message.deleted && (profile && selectEditHistory
        ? <button type="button" className="thread-edit-history" aria-label={t("Edit history")}
          onClick={() => selectEditHistory(profile)}>{t("edited")}</button>
        : <span>{t("edited")}</span>)}
      {date ? <time dateTime={date.iso}>{date.time}</time> : <span>{t("Unknown time")}</span>}
      {message.direction === "out" && message.delivery && <span>{deliveryLabel(message.delivery, renderNotice)}</span>}
      {hasActions && <button ref={trigger} type="button" className="thread-action-trigger" disabled={disabled && !menuOpen}
        aria-label={t("Message actions")} title={t("Message actions")} aria-haspopup="menu" aria-expanded={menuOpen}
        aria-controls={menuOpen ? menuId : undefined} data-selected={selected || undefined}
        onClick={event => setMenu(menuOpen ? null : { anchor: event.currentTarget })}
        onKeyDown={event => {
          if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "ContextMenu"
            && !(event.key === "F10" && event.shiftKey)) return;
          event.preventDefault();
          setMenu({ anchor: event.currentTarget, last: event.key === "ArrowUp" });
        }}><Ellipsis size={16} aria-hidden="true" /></button>}
    </footer>
    {profile && selectReplies && comments !== null && <button type="button" className="thread-comments" disabled={disabled}
      onClick={() => selectReplies(profile, true)}>
      <MessageCircle size={16} aria-hidden="true"/>
      {comments === 0 ? t("Leave a comment") : formatCommentCount(locale, comments)}
      <ChevronRight size={16} aria-hidden="true"/>
    </button>}
    {menuOpen && <MessageActionMenu id={menuId} origin={menu} items={items} itemsDisabled={disabled} close={closeMenu}
      reactions={inlineReactions && <MessageMenuReactions
        key={JSON.stringify([reactionThread, message.messageId, message.rowKey])} client={client} thread={reactionThread}
        messageId={message.messageId} permissions={permissions} />} />}
  </article>;
}

function ServicePinButton({ description, disabled, open }: { description: string; disabled: boolean; open: () => void }) {
  const { t } = useLocale();
  const descriptionId = useId();
  return <button type="button" className="thread-service-chip" aria-label={t("Open pinned message")}
    aria-describedby={descriptionId} disabled={disabled} onClick={open}>
    <span id={descriptionId}><MessagePreview><span dir="auto">{description}</span></MessagePreview></span>
  </button>;
}

type ServicePinMode = "original" | "cached" | null;
type ScrollTarget = { bottom: true } | { key: string; inset: number; prepending: boolean } | { unread: string };
type DownloadHistoryHold = { deferred: number; covered: number; pending?: Promise<HistoryPage | null | undefined> };

const readHistoryStaleNotice = "Saved history changed. Reload it before marking the conversation read.";

function SelectedThread({ client, audioPlayer, chat, plugin, account, mediaAccess, focusedPage, batchForward, unreadAttention, readOnOpen, automaticRead, servicePins, historyDropSurface, dismissEscape, onBack }: {
  onBack?: () => void; client: CoreClient; audioPlayer: ReturnType<typeof persistentAudio>; chat: ChatSummary; plugin?: PluginSummary | null; account?: AccountSummary | null; mediaAccess?: MediaAccess; focusedPage?: HistoryPage|null;
  batchForward?: boolean; unreadAttention?: boolean; readOnOpen?: AutomaticReadIntent | null;
  automaticRead?: (() => boolean) | null;
  servicePins?: ServicePinMode;
  historyDropSurface?: RefObject<HTMLDivElement | null>;
  dismissEscape?: Ref<() => boolean>;
}) {
  const { t, renderNotice, locale, formatNumber } = useLocale();
  const { thread } = chat;
  const activity = chatActivityFor(useChatActivities(), thread, false, performance.now());
  const localActivity = useLocalActivity(client, thread, chat.kind === "dm");
  const contactStatus = useContactActivityStatus(localActivity.view);
  const activitySubject = localActivity.view
    ? JSON.stringify([thread.accountId, thread.chatId, localActivity.view.userId, localActivity.view.incarnation]) : null;
  const [activityProfile, setActivityProfile] = useState<string | null>(null);
  useEffect(() => { setActivityProfile(null); }, [activitySubject]);
  const clearLedger=useMemo(()=>groupActionLedger(client),[client]);
  const [,renderClearLedger]=useState(0);
  useEffect(()=>{const changed=()=>renderClearLedger(v=>v+1);clearLedger.listeners.add(changed);return()=>{clearLedger.listeners.delete(changed);};},[clearLedger]);
  const unknownClear=clearLedger.receipts.some(receipt=>receipt.field==="clearHistory"&&receipt.phase==="unknown"&&receipt.thread.accountId===thread.accountId&&receipt.thread.chatId===thread.chatId);
  const [page, setPage] = useState<HistoryPage | null>(null);
  const latestReadPage = useRef<HistoryPage | null>(null);
  const thumbnailHistory = useRef<{ epoch: number; page: HistoryPage | null }>({ epoch: 0, page: null });
  const readResultEpoch = useRef(0);
  const unreadCount = chat.unreadCount;
  const markedUnread = chat.markedUnread === true;
  const unreadSummary = useMemo(() => ({ unreadCount, markedUnread }), [unreadCount, markedUnread]);
  const currentUnread = useRef(unreadSummary);
  const openReadCurrent = useRef<{ intent: AutomaticReadIntent; stop: () => void } | null>(null);
  const automaticDeparture = useRef<{ readScopeIdentity: string; stop: () => void } | null>(null);
  const liveReadTargets = useRef(new Set<string>());
  const regularLatest = useRef<HistoryPage | null>(null);
  useLayoutEffect(() => { currentUnread.current = unreadSummary; }, [unreadSummary]);
  const spentRead = useRef<{ proof: string; row: string; readScopeRevision?: string; unreadSummary: typeof unreadSummary } | null>(null);
  const unresolvedReadRow = useRef<string | null>(null);
  const [markingRead, setMarkingRead] = useState(false);
  const [readNotice, setReadNotice] = useState("");
  const readSupported = typeof client.markConversationRead === "function" && conversationReadSupport(chat, account, plugin);
  const readConnected = readSupported && account?.enabled === true && account.phase === "running"
    && account.state === "connected" && !account.reconnecting && plugin?.phase === "running";
  const readConnectedNow = useRef(false);
  useLayoutEffect(() => {
    readConnectedNow.current = readConnected;
    if (!readConnected) setReadNotice("");
    return () => { readConnectedNow.current = false; ++readResultEpoch.current; };
  }, [client, readConnected]);
  const unreadAtOpen = useRef(focusedPage ? 0 : chat.unreadCount);
  const [unreadMarker, setUnreadMarker] = useState<ReturnType<typeof unreadStart>>(null);
  const [emojiPreview, setEmojiPreview] = useState<MessageEmoji | null>(null);
  const streamerMode = useStreamerMode();
  const [profile, setProfile] = useState<Exclude<ProfileTarget, { kind: "own" }> | null>(null);
  const [replyPanel,setReplySource]=useState<{ selection: ReplySelection; comments: boolean }|null>(null);
  const replySource = replyPanel?.selection ?? null;
  const [extraSource,setExtraSource]=useState<MessageExtraTarget|null>(null);
  const [editHistory,setEditHistory]=useState<ReplySelection|null>(null);
  const [requestsOpen,setRequestsOpen]=useState(false);
  const [membersOpen, setMembersOpen] = useState(false);
  const [sharedMediaOpen, setSharedMediaOpen] = useState(false);
  const [pinned, setPinned] = useState(false);
  const [scheduledOpen, setScheduledOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const searchButton = useRef<HTMLButtonElement>(null);
  const [actionsOpen, setActionsOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const actionsId = useId();
  const actionsRoot = useRef<HTMLDivElement>(null);
  const actionsButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!actionsOpen) return;
    const root = actionsRoot.current;
    if (!root) return;
    function closeOutside(event: PointerEvent) {
      if (event.target instanceof Node && !root?.contains(event.target)) setActionsOpen(false);
    }
    root.ownerDocument.addEventListener("pointerdown", closeOutside);
    return () => root.ownerDocument.removeEventListener("pointerdown", closeOutside);
  }, [actionsOpen]);
  function closeActions() {
    setActionsOpen(false);
    actionsButton.current?.focus({ preventScroll: true });
  }
  function runAction(action: () => void) {
    return () => { closeActions(); action(); };
  }
  const focusSearchOnOpen = useRef(false);
  const [cachedFocus, setCachedFocus] = useState(false);
  useLayoutEffect(() => {
    regularLatest.current = page === latestReadPage.current && !cachedFocus ? page : null;
  }, [page, cachedFocus]);
  const focusRow = useRef<string | null>(null);
  const globalPage = useRef<HistoryPage | null>(null);
  const skipFirstRead = useRef(false);
  const navigationEpoch = useRef(0);
  const attention = useMemo(() => unreadAttentionSession(client), [client]);
  const retainedTargetWindow = useRef(false);
  const downloadHistoryHold = useRef<DownloadHistoryHold | null>(null);
  const attentionAvailable = unreadAttention === true && account?.enabled === true && account.phase === "running"
    && account.state === "connected" && !account.reconnecting && plugin?.phase === "running"
    && typeof client.listUnreadAttention === "function" && typeof client.openUnreadAttention === "function"
    && typeof client.markUnreadAttentionRead === "function";
  const mentionAvailable = attentionAvailable && unreadAttentionSupport("mention", chat, account, plugin);
  const reactionAvailable = attentionAvailable && unreadAttentionSupport("reaction", chat, account, plugin);
  const attentionCurrent = useRef({ mention: false, reaction: false });
  const [attentionNotice, setAttentionNotice] = useState("");
  useLayoutEffect(() => {
    attentionCurrent.current = { mention: mentionAvailable, reaction: reactionAvailable };
    setAttentionNotice("");
    return () => {
      attentionCurrent.current = { mention: false, reaction: false };
      retainedTargetWindow.current = false;
      attention.invalidate();
    };
  }, [attention, mentionAvailable, reactionAvailable]);
  const pinAccess = useRef<ServicePinMode>(null);
  const pinNavigationEpoch = useRef(0);
  useLayoutEffect(() => {
    pinAccess.current = servicePins ?? null;
    return () => { pinAccess.current = null; ++pinNavigationEpoch.current; };
  }, [client, servicePins]);
  const previewNav=useMemo(()=>previewNavigation(client,thread),[client,threadId(thread)]);
  const [,renderPreview]=useState(0);
  useEffect(()=>previewNav.subscribe(()=>renderPreview(value=>value+1)),[previewNav]);
  useEffect(() => () => { ++navigationEpoch.current;previewNav.invalidate(); }, [previewNav]);
  function clearAutomaticDeparture() {
    const departure = automaticDeparture.current;
    automaticDeparture.current = null;
    departure?.stop();
  }
  function cancelAutomaticRead() {
    if (openReadCurrent.current) {
      openReadCurrent.current.intent.cancelled = true;
      openReadCurrent.current.stop();
      openReadCurrent.current = null;
    }
    clearAutomaticDeparture();
  }
  function stageAutomaticRead(intent: AutomaticReadIntent) {
    cancelAutomaticRead();
    const pending = { intent, stop: watchOpenReadVisibility(() => { intent.cancelled = true; }) };
    openReadCurrent.current = pending;
    return pending;
  }
  function regularLatestViewport() {
    const viewport = scroller.current;
    return !!viewport && regularLatest.current && readConnectedNow.current && automaticRead?.() === true
      && regularConversation(viewport) && viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight <= 48;
  }
  function beginNavigation(active: () => boolean = () => true, preserveAutomatic = false) {
    if (!preserveAutomatic) {
      cancelAutomaticRead();
      downloadHistoryHold.current = null;
    }
    retainedTargetWindow.current = false;
    const epoch = ++navigationEpoch.current;
    return () => active() && epoch === navigationEpoch.current;
  }
  const latestLimit = useRef(pageSize);
  const [notice, setNotice] = useState("");
  const [action, setAction] = useState<ActionSelection | null>(null);
  const [forwardSource, setForwardSource] = useState<ForwardSource | null>(null);
  const [forwardSelections, setForwardSelections] = useState<ForwardSource[]>([]);
  const [additionalForwards, setAdditionalForwards] = useState<ForwardSource[]>([]);
  const startedForwardBatch = useRef<ForwardSource | null>(null);
  const forwardEpoch = useRef(0);
  const selectionForwardEpoch = useRef<number | null>(null);
  const forwardNeedsAuth = account?.state === "auth_required";
  useLayoutEffect(() => {
    startedForwardBatch.current = null;
    setForwardSource(null);
    setAdditionalForwards([]);
    setForwardSelections([]);
  }, [client, account?.pluginId, account?.enabled, forwardNeedsAuth]);
  const canForward = forwardSupported(client) && !!plugin?.capabilities?.forward && plugin.phase === "running"
    && account?.accountId === thread.accountId && account.enabled && account.phase === "running"
    && account.state === "connected" && !account.reconnecting;
  const canSelectForward = canForward && batchForward === true && typeof client.forwardMessageToChats === "function";
  useLayoutEffect(() => { ++forwardEpoch.current; }, [client, canSelectForward, account?.pluginId]);
  function toggleForwardSelection(source: ForwardSource) {
    const key = forwardSelectionKey(source);
    setForwardSelections(current => current.some(value => forwardSelectionKey(value) === key)
      ? current.filter(value => forwardSelectionKey(value) !== key)
      : current.length < forwardSelectionLimit ? [...current, source] : current);
  }
  function openSingleForward(source: ForwardSource) {
    selectionForwardEpoch.current = null;
    setAdditionalForwards([]);
    setForwardSource(source);
  }
  const [poll, setPoll] = useState<PollSelection | null>(null);
  const [media, setMedia] = useState<MediaSelection | null>(null);
  const [viewer, setViewer] = useState<{ id: number; target: CachedMediaTarget; gallery: CachedMediaTarget[] } | null>(null);
  const viewerId = useRef(0);
  const activeViewer = useRef<typeof viewer>(null);
  function openViewer(target: CachedMediaTarget) {
    cancelAutomaticRead();
    const next = { id: ++viewerId.current, target, gallery: cachedMediaGallery(target, page) };
    activeViewer.current = next;
    setViewer(next);
  }
  function closeViewer() {
    activeViewer.current = null;
    setViewer(null);
  }
  const viewerWork=useMemo(()=>cachedMediaWork(client),[client]);
  const galleryHistory=useMemo(()=>cachedGalleryHistory(thread),[client,thread.accountId,thread.chatId,thread.topicId]);
  type GalleryOrigin = { target: CachedMediaTarget; revision: number; epoch: number };
  const galleryActionEpoch = useRef(0);
  const downloadEpoch = useRef(0);
  useLayoutEffect(() => () => { activeViewer.current = null; ++downloadEpoch.current; downloadHistoryHold.current = null; }, [client]);
  const galleryOrigins = useRef(new WeakMap<object, GalleryOrigin>());
  const galleryAccess = useRef(galleryActionDetails);
  const downloadAccess = useRef(galleryDownloadTarget);
  useLayoutEffect(() => { galleryAccess.current = galleryActionDetails; downloadAccess.current = galleryDownloadTarget; });

  const [,renderViewer]=useState(0);
  useEffect(()=>viewerWork.subscribe(()=>renderViewer(value=>value+1)),[viewerWork]);
  const [reaction, setReaction] = useState<ReactionSelection | null>(null);
  const [actionBusy, setActionBusy] = useState(false);
  const [reloadRequired, setReloadRequired] = useState(false);
  const actions = useMemo(() => actionSession(client, thread), [client, thread.accountId, thread.chatId, thread.topicId]);
  const ownScroller = useRef<HTMLDivElement>(null);
  const scroller = historyDropSurface ?? ownScroller;
  const scrollTarget = useRef<ScrollTarget | null>({ bottom: true });
  const historyAnchorFrame = useRef<number | null>(null);
  const lastScroll = useRef(0);
  const requestedOlder = useRef<string | null>(null);
  const historyTouchStart = useRef<{ id: number; x: number; y: number } | null>(null);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [floatingDate, setFloatingDate] = useState<string | null>(null);
  const dateTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => {
    if (dateTimer.current !== null) clearTimeout(dateTimer.current);
  }, []);
  const [away, setAway] = useState(false);
  const [focusedHistoryKey, setFocusedHistoryKey] = useState<string | null>(null);

  function cancelHistoryAnchor() {
    if (historyAnchorFrame.current !== null) cancelAnimationFrame(historyAnchorFrame.current);
    historyAnchorFrame.current = null;
  }

  useEffect(() => {
    if (typeof client.search !== "function" || typeof client.openCachedMessage !== "function") return;
    function openSearch(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.shiftKey || event.altKey
        || !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "f"
        || !scroller.current?.getClientRects().length || document.querySelector("dialog[open]")) return;
      event.preventDefault();
      const input = scroller.current.closest(".thread-pane")?.querySelector<HTMLInputElement>(".cached-search-form input");
      if (input) { input.focus(); input.select(); return; }
      cancelAutomaticRead();
      focusSearchOnOpen.current = true;
      setSearchOpen(true);
    }
    window.addEventListener("keydown", openSearch);
    return () => window.removeEventListener("keydown", openSearch);
  }, [client]);
  useLayoutEffect(() => {
    if (!searchOpen || !focusSearchOnOpen.current) return;
    focusSearchOnOpen.current = false;
    const input = scroller.current?.closest(".thread-pane")?.querySelector<HTMLInputElement>(".cached-search-form input");
    input?.focus();
    input?.select();
  }, [searchOpen]);

  const rows = useMemo(() => {
    let previousDay: string | undefined;
    let previousSender: string | undefined;
    const members = (page?.items ?? []).map(item => {
      if (item.kind === "gap") {
        previousSender = undefined;
        previousDay = undefined;
        return { key: historyKey(item), item, date: null, day: null, showSender: false, unread: false };
      }
      const message = item.message;
      const date = messageDate(message.sentAt, locale);
      const day = date?.day ?? t("Unknown date");
      const sender = JSON.stringify([message.direction, message.senderName, message.topicId]);
      const showSender = sender !== previousSender || day !== previousDay;
      const newDay = day !== previousDay;
      previousSender = message.serviceAction ? undefined : sender;
      previousDay = day;
      const key = historyKey(item);
      return { key, item, date, day: newDay ? day : null, showSender, unread: key === unreadMarker?.key };
    });
    return groupHistoryRows(members).map(group => ({ key: group[0].key, members: group }));
  }, [page, locale, t, unreadMarker]);

  const unreadLabel = unreadMarker?.partial ? "Earlier unread messages are outside this page" : "Unread messages";
  const hasOlder = Boolean(page?.moreOlder);
  const timestampHistory = page?.timestampHistory;
  const leading = hasOlder || timestampHistory ? 1 : 0;
  const virtual = useVirtualizer({
    count: rows.length + leading, getScrollElement: () => scroller.current,
    estimateSize: index => index < leading ? 44 : rows[index - leading]?.members[0].showSender ? 64 : 44, overscan: 8,
    getItemKey: index => index < leading ? "older" : rows[index - leading].key,
    rangeExtractor: range => {
      const indexes = defaultRangeExtractor(range);
      const rowIndex = rows.findIndex(row => row.key === focusedHistoryKey);
      const index = focusedHistoryKey === "older" ? (leading ? 0 : -1)
        : rowIndex < 0 ? -1 : rowIndex + leading;
      // Native focus scrolling and scrollToIndex's later measurement corrections
      // can move the viewport away from its active control. Keep that keyed DOM
      // row until focus leaves it; overscan alone cannot preserve keyboard focus.
      if (index >= 0 && index < range.count && !indexes.includes(index)) indexes.push(index);
      return indexes.sort((a, b) => a - b);
    },
  });

  function showScrollDate(element: HTMLDivElement) {
    const top = element.scrollTop;
    const first = virtual.getVirtualItems().find(cell => cell.start <= top && cell.end > top);
    const row = first && rows[first.index - leading]?.members[0];
    const visibleDay = first && row?.day && top - first.start < 18;
    const label = visibleDay ? null : row?.date?.day ?? null;
    setFloatingDate(label);
    if (dateTimer.current !== null) clearTimeout(dateTimer.current);
    dateTimer.current = label ? setTimeout(() => setFloatingDate(null), 1000) : null;
  }

  function rememberPosition(prepending: boolean) {
    const element = scroller.current;
    if (!element || (!prepending && element.scrollHeight - element.scrollTop - element.clientHeight < 48)) {
      scrollTarget.current = { bottom: true };
      return;
    }
    const visible = virtual.getVirtualItems().find(row => row.index >= leading && row.end > element.scrollTop);
    if (visible) scrollTarget.current = { key: String(visible.key), inset: element.scrollTop - visible.start, prepending };
  }

  function applyPage(next: HistoryPage, items: HistoryItem[], galleryRevision: number | null,
    { prepending = false, latest = false } = {}) {
    rememberPosition(prepending);
    latestLimit.current = Math.min(200, Math.max(pageSize, items.filter(item => item.kind === "message").length));
    const projected = galleryHistory.record({ ...next, items }, galleryRevision);
    latestReadPage.current = latest ? projected : null;
    if (latest) setReadNotice(current => current === readHistoryStaleNotice ? "" : current);
    setPage(projected);
    return projected;
  }

  async function readCached(active: () => boolean, background = false) {
    // Count and history ingestion notices can arrive during an exact jump.
    // Keep that explicitly selected window when the conversation list refreshes.
    const held = () => {
      if (!background) return false;
      const hold = downloadHistoryHold.current;
      if (hold) hold.deferred = galleryHistory.revision();
      return retainedTargetWindow.current || !!hold;
    };
    if (held()) return;
    if (skipFirstRead.current) { skipFirstRead.current = false; return; }
    const pending = background ? openReadCurrent.current : null;
    const current = beginNavigation(active, background);
    const galleryRevision = galleryHistory.revision();
    const readEpoch = readResultEpoch.current;
    const thumbnailEpoch = thumbnailHistory.current.epoch;
    const original = pending?.intent;
    const opening = original && !original.used && !original.cancelled && readConnectedNow.current
      && original.preferenceCurrent() && visibleConversation(scroller.current) ? original : null;
    if (original) original.used = true;
    try {
      const next = await client.history({ thread, window: { kind: "latest" }, limit: latestLimit.current });
      if (!current() || held()) return;
      const items = distinctItems(next.items);
      setCachedFocus(false);
      focusRow.current = null;
      const projected = applyPage(next, items, galleryRevision, { latest: readEpoch === readResultEpoch.current });
      if (thumbnailHistory.current.epoch === thumbnailEpoch) thumbnailHistory.current.page = projected;
      if (unreadAtOpen.current > 0) {
        const marker = unreadStart(items, unreadAtOpen.current);
        unreadAtOpen.current = 0;
        setUnreadMarker(marker);
        if (marker) scrollTarget.current = { unread: marker.key };
      }
      if (opening) await markAutomatically(opening, projected, readEpoch, current, active);
    } finally {
      pending?.stop();
      if (openReadCurrent.current === pending) openReadCurrent.current = null;
    }
  }
  function observeHistory(change: CoreChange) {
    galleryHistory.observe(change);
    if (change.kind === "storageUnavailable" || change.kind === "appLockChanged") forgetMediaDownloads(client);
    else if ((change.kind === "accountSignOutStarted" || change.kind === "accountActivityReset") && change.accountId === thread.accountId) {
      forgetMediaDownloads(client, { accountId: thread.accountId });
    }
    if (change.kind === "appLockChanged" || change.kind === "storageUnavailable" || change.kind === "reset"
      || (change.kind === "accountSignOutStarted" || change.kind === "accountActivityReset") && change.accountId === thread.accountId
      || change.kind === "chatInvalidated" && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      thumbnailHistory.current = { epoch: thumbnailHistory.current.epoch + 1, page: null };
      renderViewer(value => value + 1);
    }
    if (change.kind === "account" && change.accountId === thread.accountId && downloadHistoryHold.current) {
      downloadHistoryHold.current.deferred = galleryHistory.revision();
    }
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || change.kind === "ghostMode" || change.kind === "preferences" || change.kind === "appLockChanged"
      || change.kind === "accountVoiceCaptureReset" && change.accountId === thread.accountId
      || change.kind === "historyClear" && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      cancelAutomaticRead();
    }
    // Only the original committed incoming event authorizes a live attempt.
    // The usual account/topic notice can have started an earlier passive read.
    if (change.kind === "incomingReadTarget" && automaticRead && threadId(change.thread) === threadId(thread)
      && validReadScopeToken(change.readScopeRevision) && foreground() && regularLatestViewport()) {
      const target = { messageId: change.messageId, rowKey: change.rowKey, readScopeRevision: change.readScopeRevision };
      const key = JSON.stringify([target.messageId, target.rowKey, target.readScopeRevision]);
      const seen = liveReadTargets.current;
      if (!seen.has(key)) {
        if (seen.size >= 32) seen.delete(seen.values().next().value!);
        seen.add(key);
        stageAutomaticRead({ thread, trigger: "incoming", target, preferenceCurrent: automaticRead, used: false, cancelled: false });
        reads.reload();
      }
    }
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || change.kind === "accountVoiceCaptureReset" && change.accountId === thread.accountId
      || change.kind === "historyClear" && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      attention.invalidate();
      ++pinNavigationEpoch.current;
      retainedTargetWindow.current = false;
      setAttentionNotice("");
    }
    if (change.kind === "topics" && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      ++pinNavigationEpoch.current;
    }
    if (change.kind === "ghostMode") attention.invalidate();
    if (change.kind === "appLockChanged" || change.kind === "accountActivityReset" && change.accountId === thread.accountId) {
      ++pinNavigationEpoch.current;
      retainedTargetWindow.current = false;
    }
    if (change.kind === "appLockChanged" || change.kind === "accountSignOutStarted" && change.accountId === thread.accountId
      || (change.kind === "topics" || change.kind === "historyClear") && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      ++downloadEpoch.current;
    }
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || change.kind === "accountActivityReset" && change.accountId === thread.accountId
      || change.kind === "chatInvalidated" && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      ++galleryActionEpoch.current;
      renderViewer(value => value + 1);
    }
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || (change.kind === "topics" || change.kind === "historyClear")
        && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      latestReadPage.current = null;
      ++readResultEpoch.current;
      setReadNotice("");
    }
  }
  const reads = useAccountReads(client, thread.accountId, active => readCached(active, true), observeHistory);
  useLayoutEffect(() => {
    if (!automaticRead || !readConnected) return;
    const unwatch = watchReadForeground(() => {
      cancelAutomaticRead();
      const readScopeIdentity = regularLatest.current?.readScopeIdentity;
      if (regularLatestViewport() && validReadScopeToken(readScopeIdentity)) {
        automaticDeparture.current = { readScopeIdentity, stop: watchReadModal(clearAutomaticDeparture) };
      }
    }, () => {
      const departure = automaticDeparture.current;
      clearAutomaticDeparture();
      if (!departure || !regularLatestViewport()) return;
      stageAutomaticRead({ thread, trigger: "return", readScopeIdentity: departure.readScopeIdentity,
        preferenceCurrent: automaticRead, used: false, cancelled: false });
      reads.reload();
    });
    return () => {
      unwatch();
      clearAutomaticDeparture();
      // The explicit parent intent can still belong to this mount during
      // StrictMode effect setup. Its own effect handles its replacement.
      if (openReadCurrent.current?.intent.trigger !== "open") cancelAutomaticRead();
    };
  }, [automaticRead, client, readConnected, reads.reload]);
  useLayoutEffect(() => {
    if (!readOnOpen || readOnOpen.cancelled) return;
    const pending = stageAutomaticRead(readOnOpen);
    // The initial subscription owns the first read. A new explicit open of a
    // still-mounted mobile selection needs a new exact latest page as well.
    if (reads.subscribed) reads.reload();
    return () => {
      pending.stop();
      if (openReadCurrent.current === pending) openReadCurrent.current = null;
    };
  }, [readOnOpen, reads.reload]);
  useEffect(() => watchLocalHistory(client, thread, () => {
    cancelAutomaticRead();
    ++downloadEpoch.current;
    downloadHistoryHold.current = null;
    galleryHistory.invalidate(); attention.invalidate(); retainedTargetWindow.current = false; reads.reload();
  }), [client, thread, reads.reload, galleryHistory, attention]);
  useLayoutEffect(() => {
    if (!focusedPage || focusedPage === globalPage.current) return;
    globalPage.current = focusedPage;
    skipFirstRead.current = !reads.subscribed;
    beginNavigation();
    showCachedMessage(focusedPage);
  }, [focusedPage, reads.subscribed]);

  useEffect(()=>{let active=true,stop:(()=>void)|undefined;
    void client.subscribe(change=>{
      if (!active) return;
      if (change.kind === "accountActivityReset" && change.accountId === thread.accountId) {
        ++forwardEpoch.current;
        const receiptSource = startedForwardBatch.current;
        setForwardSource(current => current === receiptSource ? current : null);
        setForwardSelections([]);
      }
      if (change.kind === "reset" || change.kind === "historyClear"
        && change.accountId === thread.accountId && change.chatId === thread.chatId) {
        forgetMediaDownloads(client, change.kind === "reset" ? undefined : thread);
        ++navigationEpoch.current;
        ++forwardEpoch.current;
        previewNav.invalidate();
        focusRow.current = null;
        scrollTarget.current = {bottom: true};
        requestedOlder.current = null;
        latestLimit.current = pageSize;
        // Revocation closes unused reviews. A dispatched batch still needs
        // to show the original result, including after clearing its source.
        const receiptSource = startedForwardBatch.current;
        startedForwardBatch.current = receiptSource;
        setForwardSource(current => current === receiptSource ? current : null);
        setForwardSelections([]);
        setPage(null);setCachedFocus(false);setFocusedHistoryKey(null);setAction(null);setProfile(null);
        setReplySource(null);setExtraSource(null);setPoll(null);setReaction(null);setMedia(null);closeViewer();
        setSearchOpen(false);setSharedMediaOpen(false);setPinned(false);setNotice("");reads.reload();
        setEditHistory(null); setUnreadMarker(null); unreadAtOpen.current = 0; setFloatingDate(null);
      }
    }).then(value=>{if(!active)value();else stop=value;},()=>{});
    return()=>{active=false;stop?.();};
  },[client,thread.accountId,thread.chatId,previewNav,reads.reload]);

  const readInput = page !== null && page === latestReadPage.current && !cachedFocus && account
    ? latestConversationRead(thread, page, account.pluginId) : null;
  const readRow = readInput && JSON.stringify([readInput.selection.messageId, readInput.selection.rowKey]);
  const readProof = readInput && JSON.stringify([readInput.selection.ownerContext.sessionId, readInput.selection.ownerContext.contextToken]);
  function unreadForRead() {
    const previous = spentRead.current;
    return (unreadSummary.unreadCount > 0 || unreadSummary.markedUnread)
      && readProof !== previous?.proof && readRow !== unresolvedReadRow.current
      // History can refresh before the chat or topic reports that it was read.
      && (previous?.row !== readRow || previous.unreadSummary !== unreadSummary);
  }
  const canMarkRead = readConnected && !!readInput && galleryHistory.current(page) && reads.subscribed && !reads.busy
    && !reads.error && unreadForRead();
  async function submitRead(input: ConversationRead, originalPage: HistoryPage | null, admittedEpoch: number, active: () => boolean,
    stillOwner: () => boolean = () => true, settle?: (unknown: boolean) => void) {
    const request = client.markConversationRead;
    if (!request) { settle?.(false); return; }
    const { messageId, rowKey, ownerContext } = input.selection;
    const row = JSON.stringify([messageId, rowKey]);
    const proof = JSON.stringify([ownerContext.sessionId, ownerContext.contextToken]);
    const originalUnread = currentUnread.current;
    setMarkingRead(true);
    setReadNotice("");
    // A routine account notification can be the acknowledged local write.
    const current = () => active() && readConnectedNow.current && admittedEpoch === readResultEpoch.current
      && latestReadPage.current === originalPage && stillOwner();
    let unknown = false;
    try {
      if (await request.call(client, input) !== null) throw { outcomeUnknown: true };
      if (!current()) return;
      spentRead.current = { proof, row, readScopeRevision: originalPage?.readScopeRevision, unreadSummary: originalUnread };
      setReadNotice("Read status updated.");
    } catch (cause) {
      unknown = outcomeUnknown(cause);
      if (!current()) return;
      if (unknown) {
        unresolvedReadRow.current = row;
        setReadNotice("The read update could not be confirmed.");
      } else if (failureCode(cause) === "conflict" || failureCode(cause) === "not_found") {
        latestReadPage.current = null;
        setReadNotice(readHistoryStaleNotice);
      } else setReadNotice(failureText(cause));
    } finally {
      settle?.(unknown);
      if (active()) setMarkingRead(false);
    }
  }

  function markRead() {
    if (!readInput || !readProof || !readRow || !canMarkRead || !readConnectedNow.current
      || !unreadForRead() || page !== latestReadPage.current || !galleryHistory.current(page)) return;
    const admittedEpoch = readResultEpoch.current;
    reads.run(active => submitRead(readInput, page, admittedEpoch, active));
  }

  async function markAutomatically(opening: AutomaticReadIntent, originalPage: HistoryPage, readEpoch: number, navigationCurrent: () => boolean, active: () => boolean) {
    const input = account && latestConversationRead(thread, originalPage, account.pluginId);
    if (!input || !client.getGhostMode || threadId(thread) !== threadId(opening.thread)
      || opening.trigger === "incoming" && (input.selection.messageId !== opening.target.messageId
        || input.selection.rowKey !== opening.target.rowKey || originalPage.readScopeRevision !== opening.target.readScopeRevision)
      || opening.trigger === "return" && originalPage.readScopeIdentity !== opening.readScopeIdentity) return;
    const row = JSON.stringify([input.selection.messageId, input.selection.rowKey]);
    const unused = () => unresolvedReadRow.current !== row && (spentRead.current?.row !== row
      || spentRead.current.readScopeRevision !== originalPage.readScopeRevision || spentRead.current.unreadSummary !== currentUnread.current);
    const stillOwner = () => navigationCurrent() && openReadCurrent.current?.intent === opening && !opening.cancelled;
    const current = () => stillOwner() && opening.preferenceCurrent() && readConnectedNow.current && unused()
      && readEpoch === readResultEpoch.current && latestReadPage.current === originalPage && galleryHistory.current(originalPage)
      && (opening.trigger === "incoming" || currentUnread.current.unreadCount > 0 || currentUnread.current.markedUnread)
      && visibleConversation(scroller.current);
    const rendered = () => regularLatest.current === originalPage && !!scroller.current?.querySelector(".thread-row");
    const target = () => visibleReadTarget(scroller.current, input.selection);
    if (!current() || !await paintedReadTarget(current, rendered, target)) return;
    try {
      // Auto-opening stays entirely local in ghost mode; the existing manual
      // command still obeys its own Host policy.
      if ((await client.getGhostMode({})).enabled !== false) return;
    } catch { return; }
    if (!current() || !target()) return;
    const settlement = claimOpenRead(client, thread);
    if (settlement) await submitRead(input, originalPage, readEpoch, active, stillOwner, settlement);
  }

  function captionEditAvailable(selection: ActionSelection) {
    const source = selection.message;
    return page?.items.some(item => item.kind === "message" && item.message.rowKey === source.rowKey
      && item.message.messageId === source.messageId && item.message.topicId === source.topicId
      && messageActions(client, plugin, item.message).editCaption) === true;
  }

  function submitAction(mutation: MessageAction) {
    if (action?.caption && !captionEditAvailable(action)) return;
    const origin = action && galleryOrigins.current.get(action);
    if (origin && action) {
      const current = currentGalleryAction(origin, "delete");
      if (!current || mutation.kind !== "delete" || mutation.messageIds.length !== 1
        || mutation.messageIds[0] !== action.message.messageId || !mutation.revoke && !current.deletion.deleteForMe) return;
    }
    reads.run(async active => {
      beginNavigation();
      setActionBusy(true);
      const result = await actions.perform(mutation, action?.message.topicId ?? thread.topicId);
      if (!active()) return;
      setActionBusy(false);
      setAction(null);
      setNotice(result.error);
      setReloadRequired(actions.reloadRequired);
      if (result.ok) await readCached(active);
    });
  }

  function reloadActions() {
    reads.run(async active => {
      await readCached(active);
      if (!active()) return;
      actions.reloaded();
      setReloadRequired(false);
      setNotice("History reloaded. Review the message before choosing another action.");
    });
  }

  useLayoutEffect(() => {
    cancelHistoryAnchor();
    if (page?.target && focusRow.current !== null) {
      const index = rows.findIndex(row => row.members.some(member => member.item.kind === "message" && member.item.message.messageId === page.target));
      if (index >= 0) virtual.scrollToIndex(index + leading, { align: "center" });
      scrollTarget.current = null;
      return;
    }
    const target = scrollTarget.current;
    const el = scroller.current;
    if (!target || !el || !page) return;
    scrollTarget.current = null;
    if ("bottom" in target) {
      // A pending scrollToIndex retry can pull the reader back down after an upward gesture.
      if (rows.length) virtual.scrollToOffset(el.scrollHeight);
    } else if ("unread" in target) {
      const index = rows.findIndex(row => row.key === target.unread);
      // Place the unread marker once. Index retries can outlive an upward
      // scroll and can even point at a different row after a page is prepended.
      const placement = index < 0 ? undefined : virtual.getOffsetForIndex(index + leading, "start");
      if (placement) virtual.scrollToOffset(placement[0]);
    } else {
      const index = rows.findIndex(row => row.members.some(member => member.key === target.key));
      if (index >= 0) {
        // The row start is still needed when it lies beyond the maximum
        // scroll position. Clamp after adding its previous viewport inset.
        const cellIndex = index + leading;
        const row = virtual.measurementsCache[cellIndex];
        if (row) virtual.scrollToOffset(row.start + target.inset);
        if (target.prepending) {
          // Estimated rows before the old anchor acquire their real heights
          // after the prepend. Restore against the measured DOM position as
          // the virtual range settles, and yield immediately to fresh input.
          const rowKey = rows[index].key;
          let frames = 4;
          const restore = () => {
            const anchor = virtual.elementsCache.get(rowKey);
            if (anchor?.isConnected) {
              const inset = anchor.getBoundingClientRect().top - el.getBoundingClientRect().top;
              if (Math.abs(inset + target.inset) > 1) virtual.scrollToOffset(el.scrollTop + inset + target.inset);
              lastScroll.current = el.scrollTop;
            } else {
              // Compact rows can move the anchor outside overscan during measurement.
              const estimated = virtual.measurementsCache[cellIndex];
              if (estimated?.key === rowKey) virtual.scrollToOffset(estimated.start + target.inset);
            }
            historyAnchorFrame.current = --frames > 0 ? requestAnimationFrame(restore) : null;
          };
          historyAnchorFrame.current = requestAnimationFrame(restore);
        }
      }
    }
    lastScroll.current = el.scrollTop;
    setAway(el.scrollHeight - el.scrollTop - el.clientHeight > 100);
    return cancelHistoryAnchor;
  }, [page, leading, rows, virtual]);

  useLayoutEffect(() => {
    const viewport = scroller.current;
    if (!focusRow.current || !viewport) return;
    const row = Array.from(viewport.querySelectorAll<HTMLElement>("[data-message-id]")).find(element => element.dataset.messageId === focusRow.current);
    if (!row) return;
    if (row.parentElement?.classList.contains("thread-telegram-album")) {
      const member = row.getBoundingClientRect();
      const bounds = viewport.getBoundingClientRect();
      if (member.top < bounds.top || member.bottom > bounds.bottom) {
        virtual.scrollToOffset(viewport.scrollTop + member.top - bounds.top, { align: "start" });
      }
    }
    row.focus({ preventScroll: true });
    focusRow.current = null;
  });

  function showCachedMessage(next: HistoryPage, galleryRevision: number | null = null) {
    latestReadPage.current = null;
    setReadNotice("");
    setCachedFocus(true); setNotice(""); setAction(null); setForwardSource(null); setProfile(null); setReplySource(null); setPoll(null); setReaction(null);
    focusRow.current = next.target ?? null; scrollTarget.current = null;
    unreadAtOpen.current = 0;
    setUnreadMarker(null);
    setFloatingDate(null);
    latestLimit.current = pageSize;
    setPage(galleryHistory.record(next, galleryRevision));
  }
  function visitAttention(kind: UnreadAttentionKind) {
    if (!attentionCurrent.current[kind] || reads.busy || !reads.subscribed || previewNav.busy()) return;
    const scope = { thread, kind };
    reads.run(async active => {
      const current = beginNavigation(active);
      const visible = () => current() && attentionCurrent.current[kind]
        && !!scroller.current?.getClientRects().length && document.visibilityState === "visible"
        && !document.querySelector("dialog[open]:modal");
      setAttentionNotice("");
      const result = await attention.visit(scope, chat.isForum !== true || thread.topicId !== null, visible, (next, ownsFocus) => {
        const target = next.items.find(item => item.kind === "message" && item.message.messageId === next.target);
        if (target?.kind !== "message") return Promise.resolve(null);
        const rowKey = target.message.rowKey;
        const stillDisplayed = () => {
          const viewport = scroller.current;
          const row = document.activeElement;
          if (!ownsFocus() || !viewport || !(row instanceof HTMLElement) || !viewport.contains(row)
            || row.dataset.messageId !== next.target || row.dataset.messageRow !== rowKey) return false;
          const box = row.getBoundingClientRect();
          const bounds = viewport.getBoundingClientRect();
          const left = Math.max(0, bounds.left, box.left), right = Math.min(innerWidth, bounds.right, box.right);
          const top = Math.max(0, bounds.top, box.top), bottom = Math.min(innerHeight, bounds.bottom, box.bottom);
          const hit = right > left && bottom > top ? document.elementFromPoint((left + right) / 2, (top + bottom) / 2) : null;
          return !!hit && row.contains(hit);
        };
        retainedTargetWindow.current = true;
        showCachedMessage(next, galleryHistory.revision());
        // Observe rendering across a frame, including virtualized album members.
        // Reuse the exact same proof after awaiting the ghost-mode snapshot.
        return new Promise(resolve => {
          let frame = 0;
          const finish = (displayed: boolean) => {
            cancelAnimationFrame(frame);
            clearTimeout(timeout);
            resolve(displayed ? stillDisplayed : null);
          };
          const timeout = setTimeout(() => finish(false), 1500);
          const check = () => {
            if (!ownsFocus()) { finish(false); return; }
            if (stillDisplayed()) { finish(true); return; }
            frame = requestAnimationFrame(check);
          };
          frame = requestAnimationFrame(() => { frame = requestAnimationFrame(check); });
        });
      });
      if (visible()) setAttentionNotice(result);
    });
  }

  function openPreview(source:"pins"|"media",messageId:string,context:string,active:()=>boolean):Promise<string|null>{
    if(reads.busy||!reads.subscribed||previewNav.busy()||typeof client.openCachedMessage!=="function")return Promise.resolve(null);
    const current=beginNavigation(active);
    const galleryRevision = galleryHistory.revision();
    return previewNav.open(messageId,context,current,next=>{
      // Remove the modal and adopt its real target in one parent update, before
      // the History layout effect focuses the target outside the old modal.
      if(source==="pins")setPinned(false);else setSharedMediaOpen(false);
      showCachedMessage(next, galleryRevision);
    });
  }
  function clearSearchHighlight() {
    beginNavigation();
    focusRow.current = null; setPage(current => current?.target
      ? galleryHistory.record({ ...current, target: null }, galleryHistory.current(current) ? galleryHistory.revision() : null) : current);
  }

  function loadOlder(automatic = false) {
    if (!page?.moreOlder) return false;
    const head = page.items.find(item => item.kind === "message");
    const before = head?.message.messageId ?? null;
    const cursor = JSON.stringify([page.historyGeneration, page.ownerContext?.sessionId, before]);
    if (automatic && (cachedFocus || page.target || requestedOlder.current === cursor)) return false;
    const requested = reads.run(async active => {
      const current = beginNavigation(active);
      setNotice("");
      setLoadingOlder(true);
      try {
        const galleryRevision = galleryHistory.current(page) ? galleryHistory.revision() : null;
        const next = await client.history({
          thread, window: { kind: "older", before }, limit: pageSize,
        });
        if (current()) applyPage(next, prependPage(next, page.items), galleryRevision, { prepending: true });
      } catch (cause) {
        if (!current()) return;
        if (failureCode(cause) !== "invalid_request" && failureCode(cause) !== "not_found") throw cause;
        setNotice("The history cursor changed. Showing the latest messages.");
        await readCached(active);
      } finally {
        if (active()) setLoadingOlder(false);
      }
    });
    if (requested) requestedOlder.current = cursor;
    return requested;
  }

  function maybeLoadOlder(viewport: HTMLDivElement) {
    return viewport.scrollTop < 72 && !reads.busy && loadOlder(true);
  }

  function refresh() {
    reads.run(async active => {
      const current = beginNavigation(active);
      setNotice("");
      const galleryRevision = galleryHistory.revision();
      const readEpoch = readResultEpoch.current;
      const next = await client.history({ thread, window: { kind: "refresh" }, limit: latestLimit.current });
      if (current()) { setCachedFocus(false); focusRow.current = null; applyPage(next, distinctItems(next.items), galleryRevision, { latest: readEpoch === readResultEpoch.current }); }
    });
  }

  async function rereadGapWindow(active: () => boolean, count: number) {
    const galleryRevision = galleryHistory.revision();
    const next = await client.history({ thread, window: { kind: "latest" }, limit: latestLimit.current });
    let items = distinctItems(next.items);
    let moreOlder = next.moreOlder;
    // A user can fill a gap several pages back. Rebuild the previously loaded
    // range, stopping at a remaining marker so this click fills only one gap.
    while (active() && moreOlder && items.length < count && items[0]?.kind === "message") {
      const before = items[0].message.messageId;
      const older = await client.history({
        thread, window: { kind: "older", before }, limit: Math.min(200, count - items.length),
      });
      const merged = prependPage(older, items);
      moreOlder = older.moreOlder;
      if (merged.length === items.length) break;
      items = merged;
    }
    if (active()) applyPage({ ...next, moreOlder }, items, galleryRevision);
  }

  function fillGap(gapId: string) {
    reads.run(async active => {
      const current = beginNavigation(active);
      setNotice("");
      try {
        const result = await client.fillGap({ thread, gapId });
        if (current() && !result.closed) setNotice("More messages remain in this gap.");
      } catch (cause) {
        if (current()) setNotice(failureText(cause));
      }
      if (current()) {
        try {
          await rereadGapWindow(current, page?.items.length ?? pageSize);
        } catch (cause) {
          if (!current()) return;
          if (failureCode(cause) !== "invalid_request" && failureCode(cause) !== "not_found") throw cause;
          await readCached(active);
        }
      }
    });
  }

  const title = chat.title || (thread.topicId !== null ? t("Unnamed topic") : thread.chatId);
  const canReadProfile = typeof client.getSenderProfile === "function" && profileAvailable(account, plugin, "contacts.info");
  const canReadMentionProfile = !streamerMode && plugin?.pluginId === "telegram" && account?.pluginId === plugin.pluginId
    && typeof client.getMentionProfile === "function" && profileAvailable(account, plugin, "contacts.info");
  const profileMessage = profile && page?.items.find(item => item.kind === "message" && item.message.rowKey === profile.selection.rowKey
    && item.message.messageId === profile.selection.messageId);
  const profileCurrent = !!(profile && profileMessage?.kind === "message"
    && senderSelection(thread, profileMessage.message, page?.ownerContext ?? null)
    && JSON.stringify(page?.ownerContext) === JSON.stringify(profile.selection.ownerContext)
    && (profile.kind === "sender" || profileMessage.message.entities.some(entity => entity.type === "mention_name"
      && entity.offset === profile.mention.offset && entity.length === profile.mention.length && entity.userId === profile.mention.userId)));
  const replyMessage=replySource&&page?.items.find(item=>item.kind==="message"&&item.message.rowKey===replySource.rowKey&&item.message.messageId===replySource.messageId);
  const replyCurrent=!!(replySource&&replyMessage?.kind==="message"&&senderSelection(thread,replyMessage.message,page?.ownerContext??null)
    &&JSON.stringify(page?.ownerContext)===JSON.stringify(replySource.ownerContext));
  const hasReplies=plugin?.capabilities?.["replies.list"]===true&&["group","channel"].includes(chat.kind);
  const canReadReplies=hasReplies&&plugin?.phase==="running"&&account?.enabled===true&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting;
  const channelComments = canReadReplies && chat.kind === "channel" && thread.topicId === null && plugin?.pluginId === "telegram"
    && account?.pluginId === "telegram" && account.accountId === thread.accountId;
  const extrasReady=plugin?.phase==="running"&&account?.enabled===true&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting;
  const canReadEmoji = emojiSupported(plugin, "custom_emoji") && emojiMediaAvailable(account, plugin)
    && !!client.openEmojiMedia && !!client.cachedMediaSource;
  const canReadReaders=extrasReady&&plugin?.capabilities?.seen_by===true&&typeof client.listMessageReaders==="function";
  const canTranslate=extrasReady&&plugin?.capabilities?.translate===true&&typeof client.translateMessage==="function";
  const canTranscribe=extrasReady&&plugin?.capabilities?.transcribe===true&&typeof client.transcribeMessage==="function";
  const canPressBotButton=extrasReady&&plugin?.capabilities?.["bots.buttons"]===true&&typeof client.pressBotButton==="function";
  const extraMessage=extraSource&&page?.items.find(item=>item.kind==="message"&&item.message.rowKey===extraSource.selection.rowKey&&item.message.messageId===extraSource.selection.messageId);
  const currentExtra=extraSource&&extraMessage?.kind==="message"?messageExtraTarget(extraSource.kind,thread,extraMessage.message,page?.ownerContext??null,extraSource.button):null;
  const extraCurrent=!!(extraSource&&currentExtra&&currentExtra.fingerprint===extraSource.fingerprint&&JSON.stringify(currentExtra.selection)===JSON.stringify(extraSource.selection));
  const requestsAccess=groupJoinRequestsAccess(client,account,plugin,{...chat,thread:{...thread,topicId:null}});
  const hasMembers = typeof client.listChatMembers === "function" && plugin?.capabilities?.members === true
    && ["group", "supergroup", "channel"].includes(chat.kind);
  const canReadMembers = hasMembers && plugin?.phase === "running" && account?.enabled === true
    && account.phase === "running" && account.state === "connected" && !account.reconnecting;
  const hasMediaSearch = typeof client.searchMedia === "function" && mediaKinds(plugin).length > 0;
  const canSearchMedia = hasMediaSearch && plugin?.phase === "running" && account?.enabled === true
    && account.phase === "running" && account.state === "connected" && !account.reconnecting;
  const scheduledCapability = (name: string) => { const value = plugin?.capabilities?.[name]; return value === true || !!value && typeof value === "object" && !Array.isArray(value); };
  const hasScheduled = typeof client.listScheduledMessages === "function" && scheduledCapability("scheduled");
  const canReadScheduled = hasScheduled && plugin?.phase === "running" && account?.enabled === true
    && account.phase === "running" && account.state === "connected" && !account.reconnecting;
  const canReadPins = typeof client.listPinnedMessages === "function" && plugin?.capabilities?.["pins.list"] === true
    && plugin.phase === "running" && account?.phase === "running" && account.state === "connected" && !account.reconnecting;
  function galleryActionDetails(target: CachedMediaTarget) {
    if (!page || !galleryHistory.current(page)
      || !reads.subscribed || reads.busy || reads.error || reloadRequired || actionBusy) return null;
    const message = cachedMediaMessage(target, page);
    if (!message) return null;
    const exact = { ...target.thread, topicId: message.topicId };
    const source = replySelection(exact, message, target.selection.ownerContext);
    const deletion = messageActions(client, plugin, message);
    const accountCurrent = account?.accountId === exact.accountId && account.enabled;
    const connected = accountCurrent && account.phase === "running" && account.state === "connected" && !account.reconnecting
      && account.pluginId === plugin?.pluginId;
    const allowed: CachedViewerAction[] = ["show"];
    if (accountCurrent && typeof client.listMediaJobs === "function"
      && mediaPermissions(client, plugin, account, mediaAccess, message, target.attachmentId).save) allowed.push("save");
    if (connected && canForward && source) allowed.push("forward");
    if (connected && deletion.delete) allowed.push("delete");
    return { page, exact, message, source, deletion, allowed };
  }

  function galleryDownloadTarget(target: CachedMediaTarget) {
    if (typeof client.listMediaJobs !== "function" || account?.accountId !== target.thread.accountId
      || account.pluginId !== plugin?.pluginId || threadId(target.thread) !== threadId(thread)) return null;
    const message = cachedMediaMessage(target, page);
    if (!message || !mediaPermissions(client, plugin, account, mediaAccess, message, target.attachmentId).download) return null;
    const attachment = target.attachmentId === undefined ? message.attachment : selectAlbumAttachment(message, target.attachmentId);
    // The fingerprint-checked reader supports the image/video gallery and audio playlist kinds.
    if (!attachment || !["photo", "video", "voice", "music"].includes(attachment.kind)
      || Number(attachment.bytes) > cachedMediaByteLimit) return null;
    return { target: { thread: { ...target.thread, topicId: message.topicId }, messageId: message.messageId,
      attachmentId: target.attachmentId }, generation: page?.historyGeneration };
  }

  function prepareViewerDownload(target: CachedMediaTarget) {
    const original = activeViewer.current;
    const selected = galleryDownloadTarget(target);
    if (!original || original !== viewer || !selected || !validHistoryGeneration(selected.generation)) return null;
    const generation = selected.generation;
    const epoch = galleryActionEpoch.current;
    const authority = downloadEpoch.current;
    const navigation = navigationEpoch.current;
    const anchorId = page?.target ?? target.selection.messageId;
    const anchor = cachedFocus ? page?.items.find(item => item.kind === "message" && item.message.messageId === anchorId) : null;
    const retain = anchor?.kind === "message" && typeof client.openCachedMessage === "function";
    const scopeCurrent = () => {
      const observed = downloadAccess.current(target);
      return galleryActionEpoch.current === epoch && downloadEpoch.current === authority
        && observed?.generation === generation && (!retain || navigationEpoch.current === navigation);
    };
    const current = () => activeViewer.current === original && scopeCurrent();
    const token: DownloadHistoryHold = { covered: -1, deferred: -1 };
    // Reread the entire bounded window around the original jump. A proof for
    // a single row would leave its gallery neighbors unverified.
    const readWindow = retain
      ? async (active: () => boolean, forOpen: boolean) => {
        const revision = galleryHistory.revision();
        const proof = await client.openCachedMessage({ thread, messageId: anchorId, limit: 50 });
        if (!active() || !validCachedHistory(proof, thread, anchorId) || proof.historyGeneration !== generation
          || cachedMediaOwnerChanged(target, proof.ownerContext) || forOpen && !cachedMediaObserved(target, proof, true)
          || !proof.items.some(item => item.kind === "message"
            && item.message.messageId === anchorId && item.message.rowKey === anchor.message.rowKey
            && item.message.topicId === anchor.message.topicId && !item.message.deleted)) return null;
        if (galleryHistory.revision() !== revision) return undefined;
        token.covered = revision;
        return applyPage(proof, proof.items, revision, { prepending: true });
      } : undefined;
    const refresh = readWindow ? async (active: () => boolean) => {
      const pending = readWindow(active, true);
      token.pending = pending;
      try { return await pending; }
      finally { if (token.pending === pending) token.pending = undefined; }
    } : undefined;
    const hold = readWindow ? () => {
      downloadHistoryHold.current = token;
      return () => {
        if (downloadHistoryHold.current !== token) return;
        downloadHistoryHold.current = null;
        if (token.deferred <= token.covered) return;
        // A release can be caused by closing the viewer. Recover the deferred
        // cache refresh only while the original conversation window is current.
        const recover = () => !downloadHistoryHold.current && scopeCurrent()
          && (!activeViewer.current || activeViewer.current === original);
        void (async () => {
          await token.pending?.catch(() => null);
          while (recover()) {
            if (await readWindow(recover, false).catch(() => null) !== undefined) return;
          }
        })();
      };
    } : undefined;
    return { target: selected.target, generation, current, refresh, retain: hold };
  }

  function currentGalleryAction(origin: GalleryOrigin, kind: CachedViewerAction, resolve = galleryAccess.current) {
    if (galleryHistory.revision() !== origin.revision || galleryActionEpoch.current !== origin.epoch) return null;
    const current = resolve(origin.target);
    return current?.allowed.includes(kind) ? current : null;
  }

  function gallerySelectionCurrent(selection: object, kind: CachedViewerAction, resolve = galleryAccess.current) {
    const origin = galleryOrigins.current.get(selection);
    return !origin || !!currentGalleryAction(origin, kind, resolve);
  }

  function prepareGalleryAction(kind: CachedViewerAction, target: CachedMediaTarget) {
    const origin: GalleryOrigin = { target, revision: galleryHistory.revision(), epoch: galleryActionEpoch.current };
    const original = activeViewer.current;
    if (!original || original !== viewer || !currentGalleryAction(origin, kind)) return null;
    return () => {
      if (activeViewer.current !== original) return false;
      const current = currentGalleryAction(origin, kind);
      if (!current) return false;
      const { exact, message, source, deletion } = current;
      if (kind === "show") {
        beginNavigation();
        focusRow.current = message.messageId;
        scrollTarget.current = null;
        const focused = galleryHistory.record({ ...current.page, target: message.messageId }, origin.revision);
        if (latestReadPage.current === current.page) latestReadPage.current = focused;
        setPage(focused);
      } else if (kind === "save") {
        const selection: MediaSelection = { thread: exact, message, attachmentId: target.attachmentId };
        galleryOrigins.current.set(selection, origin);
        setMedia(selection);
      } else if (kind === "delete") {
        const selection: ActionSelection = { kind: "delete", message, deleteForMe: deletion.deleteForMe };
        galleryOrigins.current.set(selection, origin);
        setAction(selection);
      } else if (source) {
        const { messageId, rowKey, ownerContext } = source;
        const selection: ForwardSource = { thread: exact, selection: { messageId, rowKey, ownerContext } };
        galleryOrigins.current.set(selection, origin);
        openSingleForward(selection);
      } else return false;
      closeViewer();
      return true;
    };
  }

  const currentMedia = media?.message && page?.items.find(item => item.kind === "message" && item.message.messageId === media.message?.messageId
    && item.message.topicId === media.thread.topicId);
  const mediaChanged = !!(media?.message && currentMedia?.kind === "message" &&
    (currentMedia.message.deleted || ["sending", "failed"].includes(currentMedia.message.delivery ?? "") ||
      attachmentRevealKey(media.thread, currentMedia.message, media.attachmentId)
      !== attachmentRevealKey(media.thread, media.message, media.attachmentId)));
  const currentReaction = reaction && page?.items.find(item => item.kind === "message" && item.message.messageId === reaction.message.messageId
    && item.message.topicId === reaction.thread.topicId);
  const reactionUnavailable = !!(currentReaction?.kind === "message" && (currentReaction.message.deleted
    || currentReaction.message.messageId.startsWith("local:") || ["sending", "failed"].includes(currentReaction.message.delivery ?? "")));
  const initials = title.trim().split(/\s+/u).slice(0, 2).map(word => Array.from(word)[0]).join("");
  function pinPlan(original: HistoryPage | null, service: Message) {
    const action = service.serviceAction;
    if (!original || !servicePins || !validServiceAction(action) || action.kind !== "pinned"
      || !action.pinTargetMessageId || action.pinTargetMessageId === service.messageId || service.topicId !== thread.topicId
      || !galleryHistory.current(original) || !validHistoryGeneration(original.historyGeneration)) return null;
    const selection = senderSelection(thread, service, original.ownerContext);
    if (!selection) return null;
    const target = action.pinTargetMessageId;
    const generation = original.historyGeneration;
    if (servicePins === "original" && client.openServicePin) {
      const open = client.openServicePin;
      return { target, originalSource: true,
        read: () => open.call(client, { thread, selection, historyGeneration: generation, targetMessageId: target, limit: 50 }) };
    }
    const cached = original.items.some(item => item.kind === "message" && item.message.messageId === target
      && item.message.topicId === thread.topicId && !item.message.deleted);
    return cached && client.openCachedMessage
      ? { target, originalSource: false, read: () => client.openCachedMessage({ thread, messageId: target, limit: 50 }) } : null;
  }

  function openPinnedService(service: Message) {
    const original = page;
    const plan = pinPlan(original, service);
    if (!original || !plan || !pinAccess.current || !reads.subscribed || reads.busy || previewNav.busy()
      || !visibleConversation(scroller.current)) return;
    reads.run(async active => {
      const navigating = beginNavigation(active);
      const epoch = pinNavigationEpoch.current;
      let obscured = false;
      const stop = watchOpenReadVisibility(() => { obscured = true; });
      const current = () => navigating() && pinAccess.current !== null && epoch === pinNavigationEpoch.current
        && !obscured && visibleConversation(scroller.current) && (plan.originalSource || galleryHistory.current(original));
      try {
        setNotice("");
        const result = await previewNav.openWith(plan.target, current, plan.read, next => {
          const owner = original.ownerContext;
          const returnedOwner = next.ownerContext;
          if (!owner || !returnedOwner || returnedOwner.accountId !== owner.accountId
            || returnedOwner.sessionId !== owner.sessionId || returnedOwner.contextToken !== owner.contextToken
            || next.historyGeneration !== original.historyGeneration || !next.items.some(item => item.kind === "message"
              && item.message.messageId === plan.target && item.message.topicId === thread.topicId && !item.message.deleted)) {
            throw { code: "conflict" };
          }
          retainedTargetWindow.current = true;
          showCachedMessage(next, galleryHistory.revision());
        });
        if (result && current()) setNotice(result);
      } finally { stop(); }
    });
  }

  // Match only the current history window. An id from another chat or topic
  // is never authority to preview a local message with a coincident id.
  const replyTargets = useMemo(() => {
    const targets = new Map<string, { message: Message; index: number } | null>();
    rows.forEach((group, index) => {
      for (const { item } of group.members) {
        if (item.kind !== "message") continue;
        const { message } = item;
        targets.set(message.messageId, targets.has(message.messageId) ? null : { message, index });
      }
    });
    return targets;
  }, [rows]);
  const [replyJump, setReplyJump] = useState<{ source: Message } | null>(null);
  const pendingReplyFocus = useRef(false);
  useLayoutEffect(() => {
    if (!replyJump || !pendingReplyFocus.current) return;
    if (replyTargets.get(replyJump.source.messageId)?.message !== replyJump.source) {
      setReplyJump(null);
      return;
    }
    const row = scroller.current?.querySelector<HTMLElement>("[data-reply-jump]");
    if (row) {
      pendingReplyFocus.current = false;
      row.focus({ preventScroll: true });
      row.scrollIntoView({ block: "nearest" });
    }
  });

  function renderQuote(message: Message) {
    const ref = message.replyTo;
    if (!ref) return null;
    const target = ref.chatId === null || ref.chatId === thread.chatId ? replyTargets.get(ref.messageId) : null;
    const source = target?.message;
    const label = t("Reply to message {id}", { id: ref.messageId });
    if (!source || !target || source === message || source.topicId !== message.topicId || source.deleted
      || source.delivery === "sending" || source.delivery === "failed" || source.messageId.startsWith("local:")) {
      return <div className="message-quote thread-secondary" role="group" aria-label={t("Reply to message")}>
        <span>{reads.busy ? t("Loading history…") : t("Message text unavailable")}</span>
      </div>;
    }
    const media = streamerMode || source.attachment?.hasSpoiler ? null : source.attachment?.kind || source.mediaKind;
    const preview = source.serviceAction ? t("Service message")
      : source.entities?.some(entity => entity?.type === "spoiler") ? t("Spoiler")
      : source.text || (source.attachment || source.mediaKind ? t("Attachment") : t("Message"));
    return <ReplyQuote preview={preview} media={media} masked={streamerMode}
      direction={message.direction}
      author={source.direction === "out" ? t("You") : source.senderName || t("Reply to message")}
      incomingAuthor={source.direction === "in" ? source.senderName : null}
      label={t("Go to original message") + " · " + label}
      disabled={reads.busy || !reads.subscribed || previewNav.busy()}
      jump={() => {
        cancelHistoryAnchor();
        pendingReplyFocus.current = true;
        setReplyJump({ source });
        virtual.scrollToIndex(target.index + leading, { align: "center" });
      }} />;
  }

  function renderBubble(row: (typeof rows)[number]["members"][number]) {
    if (row.item.kind !== "message") return null;
    const message = row.item.message;
    if (Object.hasOwn(message, "serviceAction")) {
      const action = message.serviceAction;
      const description = message.deleted ? t("Deleted message") : validServiceAction(action)
        ? serviceText(action, t, message.senderName || (["dm", "direct", "private"].includes(chat.kind) ? chat.title : null), message.direction)
        : t("Service message");
      const link = !message.deleted && pinPlan(page, message);
      return <div className="thread-service">
        {link ? <ServicePinButton description={description} disabled={!reads.subscribed || reads.busy || previewNav.busy()}
          open={() => openPinnedService(message)} />
          : <span className="thread-service-chip"><MessagePreview><span dir="auto">{description}</span></MessagePreview></span>}
      </div>;
    }
    const thumbnail = chat.lastMessageThumbnail;
    const observed = page;
    const navigation = navigationEpoch.current;
    const mediaEpoch = downloadEpoch.current;
    const owner = observed?.ownerContext ?? null;
    const thumbnailCurrent = () => observed !== null && validHistoryGeneration(observed.historyGeneration) && observed === latestReadPage.current
      && thumbnailHistory.current.page === observed && galleryHistory.current(observed);
    const inlinePreview = reads.subscribed && !streamerMode && !cachedFocus && thread.topicId === null && message.topicId === null
      && validChatThumbnail(thumbnail) && thumbnail.messageId === message.messageId && thumbnail.rowKey === message.rowKey
      && message.attachment?.hasSpoiler === false && message.attachment.kind === thumbnail.kind && !albumAttachments(message).length
      && thumbnailCurrent() && cachedMediaTarget(thread, message, owner) && owner
      && client.openChatThumbnail && client.cachedMediaSource
      ? <ChatThumbnail key={JSON.stringify([thumbnail, owner.sessionId, owner.contextToken, observed?.historyGeneration])}
        client={client} thread={thread} thumbnail={thumbnail} scroller={scroller} current={thumbnailCurrent} placement="history" /> : null;
    return (
      <Bubble thread={thread} message={row.item.message} date={row.date} showSender={row.showSender} client={client} plugin={plugin} account={account} mediaAccess={mediaAccess}
        mediaCurrent={() => galleryHistory.current(observed) && navigationEpoch.current === navigation && downloadEpoch.current === mediaEpoch}
        inlinePreview={inlinePreview} quote={renderQuote(message)}
        profileOwnerContext={page?.ownerContext ?? null}
        viewerBusy={viewerWork.busy()} selectViewer={openViewer}
        selectEmoji={canReadEmoji ? setEmojiPreview : undefined}
        selectProfile={canReadProfile ? selection => setProfile({ kind: "sender", thread, selection }) : undefined}
        selectMentionProfile={canReadMentionProfile && reads.subscribed
          ? (selection, mention) => setProfile({ kind: "mention", thread, selection, mention }) : undefined}
        channelComments={channelComments} selectReplies={canReadReplies?(selection, comments)=>setReplySource({selection, comments}):undefined}
        selectReaders={canReadReaders?setExtraSource:undefined} selectTranslation={canTranslate?setExtraSource:undefined}
        selectTranscription={canTranscribe?setExtraSource:undefined}
        selectBotButton={canPressBotButton?setExtraSource:undefined}
        selectForward={canForward ? openSingleForward : undefined}
        forwardSelections={forwardSelections} toggleForwardSelection={canSelectForward ? toggleForwardSelection : undefined}
        selectEditHistory={client.listMessageEditHistory?setEditHistory:undefined}
        ownerContext={chat.canPost === false ? null : page?.ownerContext ?? null}
        disabled={reads.busy || !reads.subscribed || actionBusy || reloadRequired}
        menuSuspended={!reads.subscribed || actionBusy || reloadRequired}
        select={setAction} selectPoll={setPoll} selectMedia={setMedia} selectReactions={setReaction} />
    );
  }

  useImperativeHandle(dismissEscape, () => () => {
    if (actionsOpen) {
      closeActions();
      return true;
    }
    if (searchOpen) {
      clearSearchHighlight();
      setSearchOpen(false);
      searchButton.current?.focus();
      return true;
    }
    if (!forwardSelections.length) return false;
    setForwardSelections([]);
    return true;
  });

  const canExportTopic = thread.topicId !== null && mediaAccess?.saveCopy === true && !!client.exportChat
    && !thread.chatId.startsWith("local:");
  return <section className={"thread-pane"+(cachedFocus?" thread-pane-cached-focus":"")} aria-label={t("Conversation")}>
    {unknownClear&&<p role="status" className="thread-notice">{t("Cached messages may be stale after an unknown history clear.")}</p>}
    <header className="thread-header">
      {onBack && <button type="button" className="back-to-chats" aria-label={t("Chats")} title={t("Chats")} onClick={onBack}>
        <ArrowLeft size={21} aria-hidden="true" />
      </button>}
      <ChatAvatar key={JSON.stringify([thread.accountId,thread.chatId])} client={client} thread={thread} initials={initials}
        available={account?.enabled===true&&account.state==="connected"&&!account.reconnecting
          &&plugin?.phase==="running"&&plugin.capabilities?.avatars===true} />
      <div className="thread-heading"><h2 dir="auto">{activitySubject
        ? <button className="thread-profile-title" type="button" aria-label={t("Open profile for {name}", { name: title })}
          onClick={() => setActivityProfile(activitySubject)}>{title}</button> : title}</h2>
        <span aria-live="polite">{activity ? <ChatActivityLabel action={activity} /> : <>
          {contactStatus ?? chatKind(chat.kind, renderNotice)}{thread.topicId !== null && <> · {t("Topic")}</>}
        </>}</span>
      </div>
      {readSupported && <button type="button" className="thread-header-button" aria-label={t("Mark conversation read")}
        title={t("Mark conversation read")} disabled={!canMarkRead} onClick={markRead}><CheckCheck size={19} aria-hidden="true" /></button>}
      {typeof client.search === "function" && typeof client.openCachedMessage === "function" && <button type="button" ref={searchButton}
        className="thread-header-button thread-search-button" aria-label={t("Search saved messages")} title={t("Search saved messages")}
        aria-expanded={searchOpen} onClick={() => { if (searchOpen) clearSearchHighlight(); setSearchOpen(value => !value); }}>
        <Search size={19} aria-hidden="true" />
      </button>}
      <div className="thread-header-actions" ref={actionsRoot} onBlur={event => {
        if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) setActionsOpen(false);
      }}>
        <button type="button" className="thread-header-button" ref={actionsButton} aria-expanded={actionsOpen}
          aria-controls={actionsId} aria-label={t("More conversation actions")} title={t("More conversation actions")}
          onClick={() => setActionsOpen(value => !value)}><Ellipsis size={20} aria-hidden="true" /></button>
        <div className="thread-action-list" id={actionsId} hidden={!actionsOpen} role="group" aria-label={t("More conversation actions")}>
          {hasMembers && <button type="button" disabled={!canReadMembers} onClick={runAction(() => setMembersOpen(true))}>{t("Members")}</button>}
          {requestsAccess.read && <button type="button" onClick={runAction(() => setRequestsOpen(true))}>{t("Requests")}</button>}
          {hasMediaSearch && <button type="button" disabled={!canSearchMedia} onClick={runAction(() => setSharedMediaOpen(true))}>{t("Shared media")}</button>}
          {plugin?.capabilities?.["pins.list"] === true && typeof client.listPinnedMessages === "function" &&
            <button type="button" disabled={!canReadPins} onClick={runAction(() => setPinned(true))}>{t("Pinned messages")}</button>}
          {hasScheduled && <button type="button" disabled={!canReadScheduled} onClick={runAction(() => setScheduledOpen(true))}>{t("Scheduled")}</button>}
          {typeof client.listMediaJobs === "function" && <button type="button" onClick={runAction(() => setMedia({ thread, message: null }))}>{t("Attachment jobs")}</button>}
          <button type="button" onClick={runAction(refresh)} disabled={reads.busy || !reads.subscribed}>{t("Refresh")}</button>
          {canExportTopic && <button type="button" onClick={runAction(() => setExportOpen(true))}>{t("Export topic")}</button>}
          {hasGhostMode(client) && <ThreadGhostMode client={client}/>}
        </div>
      </div>
    </header>
    {canExportTopic && exportOpen && <ChatExportDialog client={client} row={chat} close={() => setExportOpen(false)} />}
    {typeof client.search === "function" && typeof client.openCachedMessage === "function" && <CachedSearchPanel client={client} thread={thread}
      serverHistory={extrasReady && thread.topicId === null && plugin?.capabilities?.["history.sample_before"] === true
        && typeof client.sampleHistoryBefore === "function"}
      visible={searchOpen} historyBusy={reads.busy || !reads.subscribed || previewNav.busy()} beginNavigation={beginNavigation}
      opened={showCachedMessage} clearHighlight={clearSearchHighlight} close={() => setSearchOpen(false)} />}
    {cachedFocus && <div className="thread-status" role="status"><span>{t("Viewing a saved message. History gaps may remain.")}</span>
      <button type="button" disabled={reads.busy || !reads.subscribed} onClick={() => reads.run(async active => {
        await readCached(active); if (active()) scrollTarget.current = { bottom: true };
      })}>{t("Back to latest saved messages")}</button></div>}
    {!!forwardSelections.length && <div className="thread-status thread-forward-selection" role="group" aria-label={t("Selected messages")}>
      <span aria-live="polite">{t("Selected messages: {count}", { count: formatNumber(forwardSelections.length) })}</span>
      <button type="button" disabled={!canSelectForward || !reads.subscribed || reloadRequired} onClick={() => {
        const [first, ...rest] = forwardSelections;
        if (!first) return;
        selectionForwardEpoch.current = forwardEpoch.current;
        setAdditionalForwards(rest);
        setForwardSource(first);
      }}>{t("Forward selected messages")}</button>
      <button type="button" onClick={() => setForwardSelections([])}>{t("Clear selection")}</button>
    </div>}
    {attentionNotice && <div className="thread-status" role="status">{renderNotice(attentionNotice)}</div>}
    {readSupported && (markingRead || readNotice) && <div className="thread-status" role="status">
      <span>{markingRead ? t("Marking conversation read…") : renderNotice(readNotice)}</span>
      {readNotice === readHistoryStaleNotice
        && <button type="button" disabled={reads.busy || !reads.subscribed} onClick={reads.reload}>{t("Reload history")}</button>}
    </div>}
    {(reads.error || notice) && <div className="thread-status" role="status">
      <span>{renderNotice(reads.error || notice)}</span>
      {reads.error && <button type="button" onClick={reads.reload} disabled={reads.busy}>{t("Reload history")}</button>}
      {reloadRequired && <button type="button" onClick={reloadActions} disabled={reads.busy || !reads.subscribed}>{t("Reload before another action")}</button>}
    </div>}
    <div className="thread-stage">
      <ChatWallpaperLayer client={client} thread={thread}/>
      {floatingDate && <div className="thread-day thread-floating-date" aria-hidden="true">{floatingDate}</div>}
      <div ref={scroller} className="thread-scroll" tabIndex={0} aria-label={t("Message history")}
        aria-busy={reads.busy}
        onPointerDown={cancelHistoryAnchor}
        onWheel={event => {
          cancelHistoryAnchor();
          // An upward gesture on a short timeline or at the exact top can
          // request another page even though the browser never moves it.
          if (!event.ctrlKey && event.deltaY < -Math.abs(event.deltaX)) maybeLoadOlder(event.currentTarget);
        }}
        onKeyDown={event => {
          if (event.target !== event.currentTarget) return;
          cancelHistoryAnchor();
          if (["ArrowUp", "PageUp", "Home"].includes(event.key) && maybeLoadOlder(event.currentTarget)) event.preventDefault();
        }}
        onTouchStart={event => {
          const touch = event.touches[0];
          historyTouchStart.current = event.touches.length === 1 && event.currentTarget.contains(event.target as Node)
            ? { id: touch.identifier, x: touch.clientX, y: touch.clientY } : null;
        }}
        onTouchEnd={event => {
          const start = historyTouchStart.current;
          historyTouchStart.current = null;
          const touch = event.changedTouches[0];
          if (start && touch?.identifier === start.id && !event.touches.length
            && touch.clientY - start.y > Math.max(24, Math.abs(touch.clientX - start.x))) maybeLoadOlder(event.currentTarget);
        }}
        onTouchCancel={() => { historyTouchStart.current = null; }}
        onScroll={event => {
          const el = event.currentTarget;
          const upward = el.scrollTop < lastScroll.current;
          lastScroll.current = el.scrollTop;
          setAway(el.scrollHeight - el.scrollTop - el.clientHeight > 100);
          showScrollDate(el);
          if (upward && historyAnchorFrame.current === null) maybeLoadOlder(el);
        }}>
        <div className="thread-virtual" style={{ height: virtual.getTotalSize() }}>
          {virtual.getVirtualItems().map(cell => {
            const group = rows[cell.index - leading];
            const row = group?.members[0];
            const standaloneMessage = group?.members.length === 1 && row?.item.kind === "message" ? row.item.message : null;
            return <div className={"thread-row" + (standaloneMessage && page?.target === standaloneMessage.messageId ? " thread-search-target" : "")}
              key={cell.key} data-index={cell.index} data-message-id={standaloneMessage?.messageId} data-message-row={standaloneMessage?.rowKey}
              onFocusCapture={() => setFocusedHistoryKey(String(cell.key))}
              onBlurCapture={event => {
                const next = event.relatedTarget;
                if (event.currentTarget.contains(next)) return;
                // The popup is portaled out of the scroller, but focus in it still belongs to this row.
                const menu = next?.closest(".thread-action-menu");
                if (menu && Array.from(event.currentTarget.querySelectorAll(".thread-action-trigger[aria-controls]"))
                  .some(trigger => trigger.getAttribute("aria-controls") === menu.id)) return;
                setFocusedHistoryKey(current => current === String(cell.key) ? null : current);
              }}
              data-reply-jump={replyJump && standaloneMessage === replyJump?.source ? "" : undefined}
              tabIndex={standaloneMessage && (standaloneMessage === replyJump?.source || page?.target === standaloneMessage.messageId) ? -1 : undefined} ref={virtual.measureElement}
              style={{ transform: 'translateY(' + cell.start + 'px)' }}>
              {!row ? <>{hasOlder && <button type="button" className="thread-page-button" onClick={() => loadOlder()} disabled={reads.busy}>
                {t(loadingOlder ? "Loading earlier messages…" : "Load earlier messages")}</button>}
                {timestampHistory && <p className="thread-history-note" role="status">{t(timestampHistory === "noProgress"
                  ? "MAX returned no earlier messages. The history may be incomplete."
                  : "MAX loads history by time and may miss messages at page boundaries.")}</p>}</>
                : row.item.kind === "gap" ? <button type="button" className="thread-page-button" disabled={reads.busy}
                  onClick={() => { if (row.item.kind === "gap") fillGap(row.item.gapId); }}>{t("Load missing messages")}</button>
                : group && <>{row.day && <div className="thread-day">{row.day}</div>}
                  {row.unread && <div className="thread-unread-divider" role="separator" aria-label={t(unreadLabel)}>{t(unreadLabel)}</div>}
                  {group.members.length === 1 ? renderBubble(row) : <div className="thread-telegram-album">
                    {group.members.map(member => member.item.kind === "message" && (
                      <div key={member.key} className={page?.target === member.item.message.messageId ? "thread-search-target" : undefined}
                        data-message-id={member.item.message.messageId} data-message-row={member.item.message.rowKey}
                        data-reply-jump={member.item.message === replyJump?.source ? "" : undefined}
                        tabIndex={member.item.message === replyJump?.source || page?.target === member.item.message.messageId ? -1 : undefined}>
                        {renderBubble(member)}
                      </div>
                    ))}
                  </div>}</>}
            </div>;
          })}
        </div>
        {rows.length === 0 && <div className="thread-empty" role="status">
          {reads.busy ? t("Loading history…") : page ? t("No cached messages") : t("History unavailable")}
        </div>}
      </div>
      <div className="thread-corner">
        {(["mention", "reaction"] as const).map(kind => {
          const count = kind === "mention" ? chat.unreadMentions : chat.unreadReactions;
          const available = kind === "mention" ? mentionAvailable : reactionAvailable;
          if (!available || count === undefined || !Number.isSafeInteger(count) || count <= 0) return null;
          const label = t(kind === "mention" ? "Jump to unread mention ({count})" : "Jump to unread reaction ({count})",
            { count: formatNumber(count) });
          const Icon = kind === "mention" ? AtSign : Heart;
          return <button key={kind} type="button" className="thread-attention" aria-label={label} title={label}
            disabled={reads.busy || !reads.subscribed || previewNav.busy()} onClick={() => visitAttention(kind)}>
            <Icon size={18} aria-hidden="true" />
            <span aria-hidden="true">{count > 999 ? "999+" : formatNumber(count)}</span>
          </button>;
        })}
        {away && rows.length > 0 && <button type="button" className="thread-latest" onClick={() => {
          beginNavigation();
          virtual.scrollToIndex(rows.length - 1 + leading, { align: "end" });
        }}>{t("Latest ↓")}</button>}
      </div>
    </div>
    {profile && <ProfileCard client={client} target={profile} account={account} plugin={plugin}
      available={(profile.kind === "mention" ? canReadMentionProfile : canReadProfile) && profileCurrent && reads.subscribed}
      close={() => setProfile(null)} localActivity={localActivity}/>}
    {activitySubject && activityProfile === activitySubject && <LocalContactProfile model={localActivity}
      title={title} accountLabel={account?.label || t("Selected account")} close={() => setActivityProfile(null)}/>}
    {replySource&&<MessageRepliesPanel key={JSON.stringify([thread, replySource])} client={client} thread={thread} selection={replySource}
      available={canReadReplies&&replyCurrent&&reads.subscribed} comments={replyPanel?.comments}
      canComment={channelComments && plugin?.capabilities?.["comments.send"] === true} commentFormatting={plugin?.capabilities?.["send.entities"]}
      title={chat.title} context={`${account?.label||t("Selected account")} · ${plugin?.name||t("Messenger")}`} close={()=>setReplySource(null)}/>}
    {extraSource&&<MessageExtrasPanel client={client} target={extraSource} available={extraCurrent&&reads.subscribed&&(extraSource.kind==="readers"?canReadReaders:extraSource.kind==="translation"?canTranslate:extraSource.kind==="transcription"?canTranscribe:canPressBotButton)}
      title={chat.title} context={`${account?.label||t("Selected account")} · ${plugin?.name||t("Messenger")}`} close={()=>setExtraSource(null)}/>}
    {editHistory && <EditHistoryPanel client={client} thread={thread} selection={editHistory} close={()=>setEditHistory(null)}/>}
    {requestsOpen&&<GroupJoinRequestsPanel key={threadId(thread)} client={client} row={{...chat,thread:{...thread,topicId:null}}} account={account} plugin={plugin} close={()=>setRequestsOpen(false)}/>}
    {membersOpen && <MembersPanel client={client} row={{...chat,thread:{...thread,topicId:null}}} thread={{ ...thread, topicId: null }} account={account} plugin={plugin} title={chat.title}
      available={canReadMembers} close={() => setMembersOpen(false)} />}
    <SharedMediaPanel client={client} thread={thread} account={account} plugin={plugin} title={chat.title} visible={sharedMediaOpen}
      available={canSearchMedia} navigationBusy={previewNav.busy()} historyReady={reads.subscribed&&!reads.busy}
      openSaved={(id,context,current)=>openPreview("media",id,context,current)} close={() => setSharedMediaOpen(false)} />
    {scheduledOpen && <ScheduledMessagesPanel client={client} thread={thread} available={canReadScheduled}
      canEdit={scheduledCapability("scheduled.edit")} canDelete={scheduledCapability("scheduled")} canSendNow={scheduledCapability("scheduled")}
      close={() => setScheduledOpen(false)} />}
    <PinnedPanel client={client} thread={thread} visible={pinned} available={canReadPins} navigationBusy={previewNav.busy()}
      historyReady={reads.subscribed&&!reads.busy} openSaved={(id,context,current)=>openPreview("pins",id,context,current)} close={() => setPinned(false)} />
    {poll && <PollPanel selection={poll} client={client} plugin={plugin} close={() => setPoll(null)} />}
    {media && <MediaJobsPanel selection={media} client={client} plugin={plugin} account={account} mediaAccess={mediaAccess}
      changed={mediaChanged || !gallerySelectionCurrent(media, "save", galleryActionDetails)}
      saveOnly={galleryOrigins.current.has(media)} current={() => gallerySelectionCurrent(media, "save")}
      close={() => setMedia(null)} />}
    {emojiPreview && <AccountDialog title={t("Emoji preview")} close={() => setEmojiPreview(null)}>
      <EmojiPreview client={client} accountId={thread.accountId} source={emojiPreview.source} label={emojiPreview.label}
        available={canReadEmoji && reads.subscribed}/>
    </AccountDialog>}
    {viewer && <CachedMediaViewer key={viewer.id} client={client} target={viewer.target} gallery={viewer.gallery} page={page} history={galleryHistory}
      actions={target => galleryActionDetails(target)?.allowed ?? []} prepareAction={prepareGalleryAction}
      prepareDownload={prepareViewerDownload} close={closeViewer} audioPlayer={audioPlayer} chatTitle={chat.title ?? ""} />}
    {reaction && <ReactionPanel selection={reaction} client={client} plugin={plugin} account={account} unavailable={reactionUnavailable} close={() => setReaction(null)} />}
    {forwardSource && forwardSupported(client) && <ForwardMessageDialog client={client} source={forwardSource} additionalSources={additionalForwards}
      available={canForward && reads.subscribed && !reloadRequired && gallerySelectionCurrent(forwardSource, "forward", galleryActionDetails)}
      current={() => gallerySelectionCurrent(forwardSource, "forward")
        && (selectionForwardEpoch.current === null || selectionForwardEpoch.current === forwardEpoch.current)}
      batchForward={batchForward === true}
      onBatchAttempt={begun => { startedForwardBatch.current = begun ? forwardSource : null; }}
      close={() => {
        startedForwardBatch.current = null;
        if (selectionForwardEpoch.current !== null) setForwardSelections([]);
        selectionForwardEpoch.current = null;
        setForwardSource(null);
        setAdditionalForwards([]);
      }}/>}
    {action && <MessageActionDialog selection={action} busy={actionBusy}
      unavailable={action.caption ? !captionEditAvailable(action) : !gallerySelectionCurrent(action, "delete", galleryActionDetails)}
      close={() => setAction(null)} submit={submitAction} />}
  </section>;
}

export function ThreadPane({ client, audioPlayer, chat, plugin, account, mediaAccess, focusedPage, batchForward, unreadAttention, readOnOpen, automaticRead, servicePins, historyDropSurface, dismissEscape, onBack }:
  ThreadPaneProps & { onBack?: () => void; audioPlayer: ReturnType<typeof persistentAudio>; readOnOpen?: AutomaticReadIntent | null; automaticRead?: (() => boolean) | null;
    servicePins?: ServicePinMode; historyDropSurface?: RefObject<HTMLDivElement | null>; dismissEscape?: Ref<() => boolean> }) {
  const { t } = useLocale();
  if (!chat) return <section className="thread-pane thread-empty" aria-label={t("Conversation")}>
    <div className="conversation-prompt"><MessageCircle size={24} aria-hidden="true" />{t("Select a conversation")}</div>
  </section>;
  return <SelectedThread onBack={onBack} key={threadId(chat.thread)} client={client} audioPlayer={audioPlayer} chat={chat} plugin={plugin} account={account} mediaAccess={mediaAccess} focusedPage={focusedPage} batchForward={batchForward} unreadAttention={unreadAttention} readOnOpen={readOnOpen} automaticRead={automaticRead} servicePins={servicePins} historyDropSurface={historyDropSurface} dismissEscape={dismissEscape} />;
}
