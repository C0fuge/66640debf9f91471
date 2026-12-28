import { chatServiceAction, serviceText } from "./thread/serviceText";
import { ChatThumbnail } from "./ChatThumbnail";
import { validChatThumbnailParams } from "../core/chatThumbnails";
import { latestChatActivity } from "../core/chatActivity";
import { ChatActivityLabel, useChatActivities } from "./ChatActivity";
import { useChatAppearance, useStreamerMode } from "../preferences/PreferencesProvider";
import { MessagePreview } from "../preferences/MessagePreview";
import { FolderRulesPanel,folderRulesAvailable } from "./folders/FolderRulesPanel";
import { folderRulesSupported } from "../core/folderRules";
import { GroupJoinPanel } from "./groups/GroupJoinPanel";
import type { PrepareCreationNavigation } from "./groups/groupCreate";
import { GroupCreatePanel } from "./groups/GroupCreatePanel";
import { useLocale, type Locale } from "../i18n";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { Archive, AtSign, FolderCog, RefreshCw, RotateCw, Tags, ChevronRight, Heart, MessageCircle, MoreHorizontal, Pin, Plus, Search, VolumeX, X } from "lucide-react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { ChatListPaneProps, ChatSummary, CoreChange, PluginSummary, AccountSummary, MediaAccess, Inventory } from "../core";
import { useSnapshot } from "./useSnapshot";
import { chatFolderKey, chatStep, chatStepKey } from "./chatNavigation";
import { ChatFlagsPanel } from "./ChatFlagsPanel";
import { folderContext,nativeInbox,supportedFolder } from "./folders/folderReads";
import { ManualFoldersPanel } from "./folders/ManualFoldersPanel";
import { manualFolderAccess } from "./folders/manualFolders";
import { LocalFoldersPanel } from "./folders/LocalFoldersPanel";
import { useLocalFolderChats, useLocalFolders } from "./folders/useLocalFolders";
import { threadId } from "./thread/shared";
import type { LocalFolder } from "../core/localFolders";
import { useFolderViews } from "./folders/useFolderViews";
import { categoryLabel, relationshipChange, useRelationshipCategories } from "./relationships/categories";
import { validRelationshipChats } from "../core/relationshipCategories";
import "./chat-list.css";
import "./folders/folders.css";
type ChatFilter={kind:"inbox"|"archive"}|{kind:"folder";folderId:string};

function rowDate(millis: string | null, locale: Locale) {
  if (millis === null || !/^-?\d+$/.test(millis)) return "";
  const date = new Date(Number(millis));
  if (Number.isNaN(date.getTime())) return "";
  return new Intl.DateTimeFormat(locale === "ru" ? "ru-RU" : "en-US",
    date.toDateString() === new Date().toDateString() ? { hour: "numeric", minute: "2-digit" } : { month: "short", day: "numeric" }).format(date);
}

export function initials(text: string) {
  const names = text.trim().split(/\s+/u);
  return [names[0], names.length > 1 ? names[names.length - 1] : ""]
    .map(name => Array.from(name ?? "")[0] ?? "").join("").toLocaleUpperCase() || "•";
}

function avatarTone(id: string) {
  let hash = 0;
  for (const letter of id) hash = (hash * 31 + letter.charCodeAt(0)) | 0;
  return Math.abs(hash) % 5;
}

interface Props extends ChatListPaneProps {
  prepareOpenThread?: PrepareCreationNavigation;
  onSnapshot?: (rows: ChatSummary[]) => void;
  account?: AccountSummary | null;
  plugin?: PluginSummary | null;
  accountName?: string;
  platformName?: string;
  platformColor?: string;
  mediaAccess?: MediaAccess;
  inventory?: Pick<Inventory, "accounts" | "plugins" | "composerAccess">;
  localAvailable?: boolean;
}

type LocalView = {
  definitions: LocalFolder[];
  active: string | null;
  select: (id: string | null) => void;
  query: string;
  setQuery: (query: string) => void;
  chats: ReturnType<typeof useLocalFolderChats>;
  manager: ReactNode;
  focus: RefObject<string | null>;
};

export function ChatListPane(props: Props) {
  const { t } = useLocale();
  const { accountId } = props;
  const [categoryId, setCategoryId] = useState<string | null>(null);
  const [active, select] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [manage, setManage] = useState(false);
  const manageOpener = useRef<HTMLButtonElement>(null);
  const focus = useRef<string | null>(null);
  const streamerMode = useStreamerMode();
  const { client } = props;
  const enabled = props.localAvailable !== false && !!client.listLocalFolders && !!client.listLocalFolderChats;
  const definitions = useLocalFolders(client, enabled);
  const supported = enabled && definitions.data !== null;
  const folders = supported ? definitions.data?.folders ?? [] : [];
  const selected = folders.some(folder => folder.id === active) ? active : null;
  const chats = useLocalFolderChats(client, selected, query, streamerMode);
  useEffect(() => {
    if (active !== null && definitions.data && !definitions.error && selected === null) select(null);
  }, [active, definitions.data, definitions.error, selected]);
  function closeManager() {
    setManage(false);
    manageOpener.current?.focus();
  }
  const manager = supported && <>
    {!!client.saveLocalFolders && <button title={t("Manage local folders")} aria-label={t("Manage local folders")} type="button" className="local-folders-entry" ref={manageOpener}
      aria-haspopup="dialog" disabled={!definitions.data || definitions.error}
      onClick={() => setManage(true)}><FolderCog size={16} aria-hidden="true" /><span className="folder-control-label">{t("Manage local folders")}</span></button>}
    {definitions.error && <p role="status">{t("Could not load local folders.")}
      <button type="button" onClick={definitions.retry}>{t("Retry")}</button></p>}
  </>;
  const local: LocalView = { definitions: folders, active: selected, select, query, setQuery, chats, manager, focus };
  return <>
    {accountId === null ? <section className="chat-pane" aria-label={t("Chats")}>
      <header className="chats-heading"><h1>{t("Chats")}</h1>{manager}</header>
      <div className="pane-message"><MessageCircle aria-hidden="true" /><p>{t(props.inventory ? "No accounts configured" : "Select an account to see its chats.")}</p></div>
    </section> : <AccountChats key={JSON.stringify([props.plugin?.pluginId, accountId])} {...props} accountId={accountId}
      categoryId={categoryId} setCategoryId={setCategoryId} local={local}/>}
    {supported && manage && definitions.data && <LocalFoldersPanel client={client} view={definitions.data}
      refreshed={definitions.retry} close={closeManager}/>}
  </>;
}

function AccountChats({ accountId, selectedThread, onSelectChat, onSnapshot, prepareOpenThread, client, account, plugin, accountName, platformName, platformColor, mediaAccess,
  categoryId, setCategoryId, inventory, local }: Props & { accountId: string; categoryId: string | null; setCategoryId: (id: string | null) => void; local: LocalView }) {
  const { t, locale, formatNumber,renderNotice } = useLocale();
  const streamerMode = useStreamerMode();
  const namedActivity = !streamerMode && account?.accountId === accountId && account.pluginId === "telegram" && plugin?.pluginId === "telegram";
  const activities = useChatActivities();
  const rowHeight = useChatAppearance().compactChatList ? 56 : 68;
  const [groupAction, setGroupAction] = useState<"create" | "join" | null>(null);
  const [groupActionsOpen, setGroupActionsOpen] = useState(false);
  const groupActionsButton = useRef<HTMLButtonElement>(null);
  const groupActions = useRef<HTMLDivElement>(null);
  const groupActionsId = useId();
  useEffect(() => {
    if (!groupActionsOpen) return;
    function dismissOutside(event: PointerEvent) {
      if (event.target instanceof Node && !groupActions.current?.contains(event.target)) setGroupActionsOpen(false);
    }
    document.addEventListener("pointerdown", dismissOutside, true);
    return () => document.removeEventListener("pointerdown", dismissOutside, true);
  }, [groupActionsOpen]);
  function openGroupAction(action: "create" | "join") {
    groupActionsButton.current?.focus();
    setGroupActionsOpen(false);
    setGroupAction(action);
  }
  const closeGroupAction = () => setGroupAction(null);
  const [rulesOpen,setRulesOpen]=useState(false),rulesOpener=useRef<HTMLButtonElement|null>(null);
  const [manualOpen,setManualOpen]=useState(false),manualOpener=useRef<HTMLButtonElement|null>(null);
  const [menu, setMenu] = useState<string | null>(null);
  const opener = useRef<HTMLButtonElement | null>(null);
  const [stalePreviews,setStalePreviews]=useState<Set<string>|null>(()=>new Set());
  const previewEpoch = useRef(0);
  const thumbnailEpoch = useRef(0);
  const [thumbnailGeneration, setThumbnailGeneration] = useState(0);
  const supportsThumbnails = !!client.openChatThumbnail && !!client.cachedMediaSource && !!client.closeCachedMedia;
  const draftEpoch = useRef(0);
  const [draftInvalidations, setDraftInvalidations] = useState(() => new Map<string, number>());
  const read = useCallback(async () => {
    const preview = previewEpoch.current;
    const draft = draftEpoch.current;
    const thumbnails = thumbnailEpoch.current;
    const rows = await client.listChats({ accountId, archived: null });
    if (preview !== previewEpoch.current) throw { code: "conflict" };
    setStalePreviews(new Set());
    return { rows, draft, thumbnails };
  }, [client, accountId]);
  const relevant = useCallback((e: CoreChange) => {
    const accountRefresh = "accountId" in e && e.accountId === accountId && (e.kind === "account" || e.kind === "topics");
    const accountReplaced = supportsThumbnails && "accountId" in e && e.accountId === accountId
      && (e.kind === "accountActivityReset" || e.kind === "accountVoiceCaptureReset");
    const thumbnailsChanged = accountRefresh || accountReplaced || e.kind === "reset" || e.kind === "storageUnavailable"
      || e.kind === "appLockChanged" || "accountId" in e && e.accountId === accountId
        && (e.kind === "historyClear" || e.kind === "composerDraft" && e.topicId === null);
    if (supportsThumbnails && thumbnailsChanged) setThumbnailGeneration(++thumbnailEpoch.current);
    if (e.kind === "reset") { ++previewEpoch.current;setMenu(null);setStalePreviews(null);return true; }
    if(e.kind==="historyClear"&&e.accountId===accountId){++previewEpoch.current;setStalePreviews(current=>current===null?null:new Set([...current,e.chatId]));return true;}
    if (e.kind === "composerDraft" && e.accountId === accountId && e.topicId === null) {
      const draft = ++draftEpoch.current;
      setDraftInvalidations(current => new Map(current).set(e.chatId, draft));
      return true;
    }
    return accountRefresh || accountReplaced;
  }, [accountId, supportsThumbnails]);
  const { data: snapshot, error, retry } = useSnapshot(client, read, relevant);
  // A read already in flight can update the list, but only a newer read can
  // restore an invalidated draft. Keep its ordinary message preview available.
  const data = useMemo<ChatSummary[] | undefined>(() => {
    if (!snapshot || !draftInvalidations.size) return snapshot?.rows;
    return snapshot.rows.map(row => {
      if ((draftInvalidations.get(row.thread.chatId) ?? 0) <= snapshot.draft || row.draftPreview === undefined) return row;
      const { draftPreview, ...chat } = row;
      return chat;
    });
  }, [snapshot, draftInvalidations]);
  useEffect(() => {
    if (!snapshot) return;
    setDraftInvalidations(current => {
      const pending = Array.from(current).filter(([, epoch]) => epoch > snapshot.draft);
      return pending.length === current.size ? current : new Map(pending);
    });
  }, [snapshot]);
  const hasCategories = typeof client.listRelationshipChats === "function" && typeof client.listRelationshipCategories === "function";
  const categories = useRelationshipCategories(client, hasCategories);
  const readCategory = useCallback(async () => {
    if (categoryId === null) return null;
    const request = { accountId, archived: null, categoryId };
    const matching = await client.listRelationshipChats?.(request);
    if (!validRelationshipChats(matching, request)) throw { code: "unavailable" };
    return { categoryId, ids: new Set(matching.map(row => row.thread.chatId)) };
  }, [client, accountId, categoryId]);
  const relevantCategory = useCallback((change: CoreChange) => relationshipChange(change)
    || (change.kind === "account" || change.kind === "topics" || change.kind === "historyClear") && change.accountId === accountId, [accountId]);
  const categoryRows = useSnapshot(client, readCategory, relevantCategory, undefined, hasCategories && categoryId !== null);
  useEffect(() => {
    if (categoryId !== null && categories.data && !categories.error && !categories.data.categories.some(row => row.id === categoryId)) {
      setCategoryId(null);
    }
  }, [categories.data, categories.error, categoryId, setCategoryId]);
  const inLocalFolder = local.active !== null;
  const filteringCategory = !inLocalFolder && hasCategories && categoryId !== null;
  const matchedCategory = filteringCategory && !categoryRows.error && categoryRows.data?.categoryId === categoryId ? categoryRows.data : null;
  const [accountQuery, setAccountQuery] = useState("");
  const query = inLocalFolder ? local.query : accountQuery;
  const setQuery = inLocalFolder ? local.setQuery : setAccountQuery;
  const [filter,setFilter]=useState<ChatFilter>({kind:"inbox"});
  const folders=useFolderViews(client,accountId,account,plugin),folderId=!inLocalFolder&&filter.kind==="folder"?filter.folderId:null;
  useLayoutEffect(()=>folders.session.scope(folderId,accountQuery),[folders.session,folderId,accountQuery]);
  useEffect(()=>{if(folderId===null||!folders.state.cache||folders.state.cacheStale)return;
    const definition=folders.state.cache.items.find(row=>row.folderId===folderId);
    if(!definition||nativeInbox(definition)){setMenu(null);setFilter({kind:"inbox"});}
  },[folderId,folders.state.cache,folders.state.cacheStale]);
  const archive=!inLocalFolder&&filter.kind==="archive",scoped=folderId!==null;
  function showAccountFilter(next: ChatFilter) {
    setMenu(null);
    if (inLocalFolder) local.select(null);
    setFilter(next);
  }
  const origins = useMemo(() => new Map(inventory?.accounts.map(origin => [origin.accountId, {
    account: origin, plugin: inventory.plugins.find(item => item.pluginId === origin.pluginId),
  }])), [inventory]);
  function context(row: ChatSummary) {
    return row.thread.accountId === accountId ? { account, plugin } : origins.get(row.thread.accountId);
  }
  const scroller = useRef<HTMLDivElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const folderControls = useRef<HTMLDivElement>(null);
  const focusChat = useRef<string | null>(null);
  const restoringLocalFocus = useRef(inLocalFolder && !!local.focus.current);
  useEffect(() => { if (data) onSnapshot?.(data); }, [data, onSnapshot]);
  const term = query.trim().toLocaleLowerCase();
  const memberView=scoped&&!folders.state.cacheStale&&folders.state.members?.folderId===folderId
    &&folders.state.members.context===folders.state.cache?.context&&folders.state.members.query===query?folders.state.members:null;
  const thumbnailsReady = supportsThumbnails && !!account && !error && !streamerMode && snapshot?.thumbnails === thumbnailGeneration;
  const thumbnailView = JSON.stringify(inLocalFolder
    ? [local.active, local.chats.previewEpoch, query] : [thumbnailGeneration, filter, categoryId, query]);
  const stillThumbnailView = () => inLocalFolder ? local.chats.previewsCurrent()
    : thumbnailEpoch.current === thumbnailGeneration && (!scoped || !!memberView && folders.session.snapshot().members === memberView);
  const candidates = inLocalFolder ? local.chats.items ?? [] : scoped?(memberView?.items.map(item=>item.chat)??[]):(data ?? []).filter(row => row.archived === archive &&
    (!term || (row.title || row.thread.chatId).toLocaleLowerCase().includes(term) ||
      stalePreviews!==null&&!stalePreviews.has(row.thread.chatId)
      && (!streamerMode || !chatServiceAction(row)) && row.lastMessagePreview?.toLocaleLowerCase().includes(term)));
  const rows = filteringCategory ? candidates.filter(row => matchedCategory?.ids.has(row.thread.chatId)) : candidates;
  const target = rows.find(row => menu === threadId(row.thread) && row.thread.topicId === null);
  const targetOrigin = target && context(target);
  useEffect(() => {
    if (menu !== null && (inLocalFolder ? local.chats.items : data) && !target) {
      setMenu(null);
      searchInput.current?.focus();
    }
  }, [menu, data, target, inLocalFolder, local.chats.items]);
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => rowHeight,
    getItemKey: index => threadId(rows[index].thread),
    overscan: 5,
  });
  function chooseChat(row: ChatSummary) {
    if (inLocalFolder && row.thread.accountId !== accountId && scroller.current?.contains(document.activeElement)) {
      local.focus.current = threadId(row.thread);
    }
    onSelectChat(row);
  }
  function stepChat(current: string | null, direction: 1 | -1, unreadOnly: boolean, moveFocus: boolean) {
    const index = chatStep(rows, current, direction, unreadOnly, row => threadId(row.thread));
    if (index < 0) return;
    const row = rows[index];
    const key = threadId(row.thread);
    setMenu(null);
    if (moveFocus) {
      const button = Array.from(scroller.current?.querySelectorAll<HTMLButtonElement>(".chat-row") ?? [])
        .find(node => node.dataset.chatKey === key);
      if (button) button.focus({ preventScroll: true });
      else focusChat.current = key;
    }
    virtual.scrollToIndex(index, { align: "auto" });
    chooseChat(row);
  }
  useEffect(() => {
    if (!client.escapeToTray || !query) return;
    function clearSearch(event: KeyboardEvent) {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing || event.repeat
        || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
        || document.querySelector('dialog[open], [role="dialog"]')) return;
      event.preventDefault();
      setQuery("");
    }
    // Clear the search before the window shortcut reaches the chat or tray.
    document.addEventListener("keydown", clearSearch);
    return () => document.removeEventListener("keydown", clearSearch);
  }, [client, query, setQuery]);
  useEffect(() => {
    function keyboard(event: KeyboardEvent) {
      if (error || menu !== null || document.querySelector("dialog[open]")) return;
      const folderNumber = chatFolderKey(event);
      if (folderNumber !== null) {
        const button = folderNumber === 0
          ? folderControls.current?.querySelector<HTMLButtonElement>("[data-default-folder]")
          : folderControls.current?.querySelectorAll<HTMLButtonElement>("button:not([data-default-folder])")[folderNumber - 1];
        if (button && !button.disabled) {
          event.preventDefault();
          button.click();
        }
        return;
      }
      const step = chatStepKey(event);
      if (!step || !rows.length) return;
      event.preventDefault();
      stepChat(selectedThread ? threadId({ ...selectedThread, topicId: null }) : null, step.direction, step.unreadOnly, false);
    }
    window.addEventListener("keydown", keyboard);
    return () => window.removeEventListener("keydown", keyboard);
  });
  useLayoutEffect(() => { virtual.measure(); }, [virtual, rowHeight]);
  useEffect(() => {
    if (!restoringLocalFocus.current) scroller.current?.scrollTo({ top: 0 });
    restoringLocalFocus.current = false;
  }, [filter, query, categoryId, local.active, local.focus]);
  useLayoutEffect(() => {
    if (!inLocalFolder || !local.focus.current) return;
    const index = rows.findIndex(row => threadId(row.thread) === local.focus.current);
    if (index >= 0) virtual.scrollToIndex(index, { align: "auto" });
  }, [inLocalFolder, local.focus, rows, virtual]);
  const definitions=folders.state.cache?.items??[],defaultInbox=definitions.find(nativeInbox);
  const folderPins=new Set(memberView?.items.filter(item=>item.folderPinned).map(item=>item.chat.thread.chatId));
  const canManage=manualFolderAccess(client,account,plugin).read;
  const canEditRules=folderRulesAvailable(account,plugin),showRules=folderRulesSupported(plugin);
  const showFolderStatus=scoped||definitions.length>0||folders.canRefresh||canManage||showRules;

  return <section className="chat-pane" aria-label={t("Chats")}>
    <header className="chats-heading">
      <div className="chats-title-row">
        <h1>{t("Chats")}</h1>
        <div className="account-caption"><span>{accountName || accountId}</span>{platformName && platformName !== accountName && <span className="platform-name">{platformName}</span>}</div>
      </div>
      <div className="chat-query">
        <div className="chat-search">
          <Search size={16} aria-hidden="true" />
          <input id="chat-filter" type="search" ref={searchInput} aria-label={t("Search chats")} placeholder={t("Search chats")} value={query} onChange={e => { setMenu(null); setQuery(e.target.value); }} />
          {query ? <button type="button" aria-label={t("Clear search")} onClick={() => { setMenu(null); setQuery(""); searchInput.current?.focus(); }}><X size={14} /></button> : !client.searchAll && <kbd>{t("Ctrl K")}</kbd>}
        </div>
        {account && plugin && prepareOpenThread && <div className="chat-group-actions" ref={groupActions}
          onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) setGroupActionsOpen(false); }}
          onKeyDown={event => {
            if (event.key !== "Escape" || !groupActionsOpen) return;
            event.stopPropagation();
            setGroupActionsOpen(false);
            groupActionsButton.current?.focus();
          }}>
          <button type="button" className="chat-group-toggle" ref={groupActionsButton}
            aria-label={t("Group actions")} title={t("Group actions")} aria-expanded={groupActionsOpen}
            aria-controls={groupActionsOpen ? groupActionsId : undefined}
            onClick={() => setGroupActionsOpen(open => !open)}><Plus size={19} aria-hidden="true" /></button>
          {groupActionsOpen && <div className="chat-group-options" id={groupActionsId} role="group" aria-label={t("Group actions")}>
            <button type="button" aria-haspopup="dialog" onClick={() => openGroupAction("create")}>{t("New group")}</button>
            <button type="button" aria-haspopup="dialog" onClick={() => openGroupAction("join")}>{t("Join by invite link")}</button>
          </div>}
        </div>}
      </div>
      {!inLocalFolder && hasCategories && (categoryId !== null || !!categories.data?.categories.length) && <label className="chat-category-filter" title={t("Relationship category")}>
        <Tags size={16} aria-hidden="true" />
        <select aria-label={t("Relationship category")} value={categoryId ?? ""} onChange={event => { setMenu(null); setCategoryId(event.target.value || null); }}>
          <option value="">{t("All relationships")}</option>
          {categoryId !== null && !categories.data?.categories.some(category => category.id === categoryId)
            && <option value={categoryId} disabled>{t("Relationship category")}</option>}
          {categories.data?.categories.map(category => <option value={category.id} key={category.id}>{categoryLabel(category.name, t)}</option>)}
        </select>
      </label>}
      {!inLocalFolder && hasCategories && categories.error && <p className="pane-error" role="status">{t("Could not load categories.")}
        <button type="button" onClick={categories.retry}>{t("Retry")}</button></p>}
      <div className="chat-folders" ref={folderControls} aria-label={t("Chat folders")}>
        {!defaultInbox&&<button type="button" data-default-folder aria-pressed={!inLocalFolder&&filter.kind==="inbox"} onClick={()=>showAccountFilter({kind:"inbox"})}><MessageCircle size={14}/>{t("Inbox")}</button>}
        {definitions.map(folder=>nativeInbox(folder)?<button key={JSON.stringify(["remote", folder.folderId])} type="button" data-default-folder aria-pressed={!inLocalFolder&&filter.kind==="inbox"} onClick={()=>showAccountFilter({kind:"inbox"})}><MessageCircle size={14}/>{t("Inbox")}</button>
          :<button key={JSON.stringify(["remote", folder.folderId])} type="button" aria-label={t("Folder {title}",{title:folder.title||t("Unnamed folder")})} title={supportedFolder(folder)?folder.title||t("Unnamed folder"):t("This folder uses unsupported matching rules.")} aria-pressed={folderId===folder.folderId}
            disabled={folders.state.cacheStale||!folderContext(folders.state.cache?.context)||!supportedFolder(folder)||typeof client.listFolderChats!=="function"}
            onClick={()=>showAccountFilter({kind:"folder",folderId:folder.folderId})}>{folder.title||t("Unnamed folder")}</button>)}
        {local.definitions.map(folder => <button key={JSON.stringify(["local", folder.id])} type="button"
          aria-label={t("Local folder {title}",{title:folder.title})} title={folder.title} aria-pressed={local.active === folder.id}
          onClick={() => { setMenu(null); local.select(folder.id); }}>{folder.title}</button>)}
        <button type="button" aria-pressed={archive} onClick={() => showAccountFilter({kind:"archive"})}><Archive size={14} />{t("Archive")}</button>
      </div>
      {local.manager && <div className="folder-cache-controls">{local.manager}</div>}
      {showFolderStatus&&<div className="folder-cache-controls">
        {showRules&&<button type="button" aria-haspopup="dialog" disabled={!canEditRules} onClick={event=>{rulesOpener.current=event.currentTarget;setMenu(null);setRulesOpen(true);}}>{t("Edit Telegram folder rules")}</button>}
        {canManage&&<button type="button" aria-haspopup="dialog" onClick={event=>{manualOpener.current=event.currentTarget;setMenu(null);setManualOpen(true);}}>{t(account?.pluginId==="max"?"Manage MAX folders":"Manage manual folders")}</button>}
        <span>{t(!folders.state.cacheStale&&folders.state.cache?.status==="refreshed"?"Refreshed folder definitions":"Cached folder definitions")}</span>
        <button title={t("Reload cached folders")} aria-label={t("Reload cached folders")} type="button" disabled={!folders.watching?.watching||folders.state.cacheBusy||folders.state.refreshBusy} onClick={folders.reloadCached}><RotateCw size={16} aria-hidden="true" /><span className="folder-control-label">{t("Reload cached folders")}</span></button>
        {folders.canRefresh&&<button title={t("Refresh folders from messenger")} aria-label={t("Refresh folders from messenger")} type="button" disabled={!folders.watching?.watching||folders.state.cacheStale||!folderContext(folders.state.cache?.context)||folders.state.cacheBusy||folders.state.refreshBusy}
          onClick={()=>void folders.refresh()}><RefreshCw size={16} aria-hidden="true" /><span className="folder-control-label">{t("Refresh folders from messenger")}</span></button>}
      </div>}
    </header>
    {showFolderStatus&&<div className="folder-local-status" aria-live="polite">
      {folders.watching?.failed&&<p role="status">{t("Could not watch folder changes. Reopen this account view.")}</p>}
      {folders.state.cacheNotice&&<p role="status">{t("Cached folders are unavailable.")} <span>{renderNotice(folders.state.cacheNotice)}</span></p>}
      {folders.state.refreshBusy&&<p role="status">{t("Reading folder definitions from the messenger…")}</p>}
      {folders.state.refreshNotice&&<p role="status">{renderNotice(folders.state.refreshNotice)}</p>}
      {folders.state.cache&&!folderContext(folders.state.cache.context)&&<p>{t("Folder context unavailable. Reload cached folders before opening a custom folder.")}</p>}
      {scoped&&folders.state.memberNotice&&<p role="status">{renderNotice(folders.state.memberNotice)}</p>}
      {scoped&&!memberView&&!folders.state.memberNotice&&folderContext(folders.state.cache?.context)&&<p role="status">{t("Reading saved chats for this folder…")}</p>}
      {memberView&&<><p>{t("Known saved chats: {count}",{count:formatNumber(BigInt(memberView.stats.known))})}</p>
        <p>{t("Membership unknown for {count} cached chats.",{count:formatNumber(BigInt(memberView.stats.unknown))})}</p>
        <p>{t("Referenced chats not saved here: {count}",{count:formatNumber(BigInt(memberView.stats.missingExplicit))})}</p>
        {memberView.truncated&&<p>{t("Only a bounded set of matching saved chats is shown. Narrow your search.")}</p>}</>}
    </div>}
    {!inLocalFolder && error && <div className="pane-error" role="status"><span>{data ? t("Chat updates are offline.") : t("Could not load chats.")}</span><button onClick={retry}>{t("Retry")}</button></div>}
    {!inLocalFolder && !data && !error && <div className="pane-message" role="status">{t("Loading chats…")}</div>}
    {filteringCategory && categoryRows.error && <div className="pane-error" role="status"><span>{t("Could not load chats for this category.")}</span>
      <button type="button" onClick={categoryRows.retry}>{t("Retry")}</button></div>}
    {filteringCategory && !matchedCategory && !categoryRows.error && <div className="pane-message" role="status">{t("Loading chats…")}</div>}
    {filteringCategory && matchedCategory && (scoped ? memberView : data) && !rows.length && <div className="pane-message" role="status">
      <MessageCircle/><p>{t("No matching chats in this category.")}</p></div>}
    {!inLocalFolder&&!filteringCategory&&!scoped&&data && !rows.length && <div className="pane-message" role="status">{archive ? <Archive /> : <MessageCircle />}<p>{term ? t("No matching chats") : archive ? t("No archived chats") : t("No chats yet")}</p></div>}
    {!filteringCategory&&scoped&&memberView&&!rows.length&&<div className="pane-message" role="status"><MessageCircle/><p>{t(term?"No matching saved chats in this folder.":"No known saved chats in this folder.")}</p></div>}
    {inLocalFolder && (local.chats.error || local.chats.pageError) && <div className="pane-error" role="status">
      <span>{t("Could not load chats for this folder.")}</span>
      <button type="button" onClick={() => local.chats.pageError ? void local.chats.loadMore() : local.chats.retry()}>{t("Retry")}</button>
    </div>}
    {inLocalFolder && !local.chats.error && !local.chats.pageError && !local.chats.items &&
      <div className="pane-message" role="status">{t("Reading saved chats for this folder…")}</div>}
    {inLocalFolder && local.chats.items && !rows.length && !local.chats.more && <div className="pane-message" role="status">
      <MessageCircle/><p>{t(term ? "No matching saved chats in this folder." : "No known saved chats in this folder.")}</p>
    </div>}
    <div className="chat-scroll" ref={scroller}>
      <ul className="chat-list" style={{ height: virtual.getTotalSize() }} aria-label={scoped || inLocalFolder ? t("Saved chats in this folder") : archive ? t("Archived chats") : t("Inbox chats")}>
        {virtual.getVirtualItems().map(item => {
          const row = rows[item.index];
          const title = row.title || row.thread.chatId;
          const key = threadId(row.thread);
          const active = selectedThread?.accountId === row.thread.accountId && selectedThread.chatId === row.thread.chatId;
          const origin = context(row);
          const name = inLocalFolder ? origin?.plugin?.name ?? origin?.account?.pluginId : platformName;
          const color = inLocalFolder ? origin?.plugin?.brandColor : platformColor;
          const originName = inLocalFolder ? origin?.account?.label || row.thread.accountId : null;
          const unread = row.unreadCount > 0 || row.markedUnread;
          const mentions = row.unreadMentions ?? 0;
          const reactions = row.unreadReactions ?? 0;
          const activity = [
            {icon:AtSign, label:"Unread mentions", count:mentions},
            {icon:Heart, label:"Unread reactions", count:reactions},
          ] as const;
          const loadingPreview = !inLocalFolder && (stalePreviews===null||stalePreviews.has(row.thread.chatId));
          const sender = row.kind === "group" && !streamerMode
            ? row.lastMessageFromSelf ? t("You:") : row.lastMessageSender && <><bdi>{row.lastMessageSender}</bdi>:</>
            : null;
          const fallback = row.lastMessageKind || t("No messages");
          const service = chatServiceAction(row);
          const composing = latestChatActivity(activities, row.thread, true, performance.now());
          const thumbnail = row.lastMessageThumbnail;
          const thumbnailAvailable = inLocalFolder
            ? supportsThumbnails && !streamerMode && !!origin?.account && local.chats.previewsCurrent()
            : thumbnailsReady;
          const showThumbnail = thumbnailAvailable && !loadingPreview && !row.draftPreview && !service && !composing
            && validChatThumbnailParams({ thread: row.thread, thumbnail });
          let preview;
          if (composing) preview = <ChatActivityLabel action={composing.action}
            actorName={namedActivity && row.kind === "group" ? composing.actorName : undefined} />;
          else if (loadingPreview) preview = t("Loading history…");
          else if (row.draftPreview) {
            preview = <MessagePreview><span className="chat-draft-label">{t("Draft:")}</span> {row.draftPreview}</MessagePreview>;
          } else if (service) {
            preview = <MessagePreview><span dir="auto">{serviceText(service, t, null, service === row.lastMessageServiceAction ? "in" : undefined)}</span></MessagePreview>;
          } else if (row.lastMessagePreview) {
            preview = <MessagePreview>{sender && <>{sender} </>}{row.lastMessagePreview}</MessagePreview>;
          } else {
            preview = <>{sender && <>{sender} </>}{fallback}</>;
          }
          return <li key={item.key} style={{ height: item.size, transform: `translateY(${item.start}px)` }} aria-posinset={item.index + 1} aria-setsize={rows.length}>
            <button className="chat-row" data-chat-id={row.thread.chatId} data-chat-key={key} aria-current={active ? "true" : undefined}
              ref={button => {
                if (button && (focusChat.current === key || local.focus.current === key)) {
                  focusChat.current = null;
                  local.focus.current = null;
                  button.focus({ preventScroll: true });
                }
              }}
              onKeyDown={event => {
                if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
                if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                event.preventDefault();
                stepChat(key, event.key === "ArrowDown" ? 1 : -1, false, true);
              }}
              onClick={() => { setMenu(null); chooseChat(row); }}>
              <span className={`row-avatar tone-${avatarTone(inLocalFolder ? key : row.thread.chatId)}`} aria-hidden="true">{initials(title)}
                {name && <i title={name} className="platform-mark" style={{ color: color && /^#[\da-f]{6}$/i.test(color) ? color : undefined }}>{Array.from(name)[0]}</i>}
              </span>
              <span className="row-copy">
                <span className="row-title-line"><strong>{title}</strong>{originName && <span className="local-folder-origin" title={originName}>{originName}</span>}<time>{rowDate(row.lastMessageAt, locale)}</time></span>
                <span className="row-preview-line">
                  {showThumbnail && thumbnail && <ChatThumbnail
                    key={JSON.stringify([thumbnailView, thumbnail.messageId, thumbnail.rowKey, thumbnail.revision, thumbnail.kind])}
                    client={client} thread={row.thread} thumbnail={thumbnail} scroller={scroller} current={stillThumbnailView} />}
                  <span className="preview">{preview}</span>
                  {row.pinned && <Pin size={13} aria-label={t("Pinned")} />}
                  {folderPins.has(row.thread.chatId)&&<Pin size={13} aria-label={t("Pinned in this folder")}/>}
                  {row.muted && <VolumeX size={14} aria-label={t("Muted")} />}
                  {unread && <span aria-label={row.unreadCount ? t("{count} unread", { count: formatNumber(row.unreadCount) }) : t("Unread")} className={`unread ${row.muted ? "is-muted" : ""} ${!row.unreadCount ? "dot" : ""}`}>{row.unreadCount ? (row.unreadCount > 999 ? "999+" : formatNumber(row.unreadCount)) : ""}</span>}
                  {activity.map(({icon:Icon,label,count})=> count > 0 && <span key={label} className={`unread unread-activity ${row.muted ? "is-muted" : ""}`}
                    role="img" aria-label={`${t(label)} · ${formatNumber(count)}`}>
                    <Icon size={11} aria-hidden="true" />{count > 1 && (count > 999 ? "999+" : formatNumber(count))}
                  </span>)}
                  {active && !unread && mentions === 0 && reactions === 0 && <ChevronRight size={13} aria-hidden="true" />}
                </span>
              </span>
            </button>
            {origin?.account && origin.plugin && row.thread.topicId === null && !row.thread.chatId.startsWith("local:") &&
              <button type="button" className="chat-menu-button" aria-haspopup="dialog" aria-expanded={menu === key}
                aria-label={t("Chat preferences for {title}", { title })} onClick={e => { opener.current = e.currentTarget; setMenu(key); }}>
                <MoreHorizontal size={16} aria-hidden="true" /></button>}
          </li>;
        })}
      </ul>
    </div>
    {inLocalFolder && local.chats.more && !local.chats.pageError && <div className="folder-cache-controls local-folder-pages">
      <button type="button" disabled={local.chats.busy} onClick={() => void local.chats.loadMore()}>{t("Load more chats")}</button>
    </div>}
    {groupAction === "join" && account && plugin && prepareOpenThread && <GroupJoinPanel key={account.accountId} client={client} account={account} plugin={plugin} prepareOpenThread={prepareOpenThread} close={closeGroupAction} />}
    {groupAction === "create" && account && plugin && prepareOpenThread && <GroupCreatePanel client={client} account={account} plugin={plugin} prepareOpenThread={prepareOpenThread} close={closeGroupAction} />}
    {rulesOpen&&account&&plugin&&<FolderRulesPanel client={client} account={account} candidates={folders.state.cacheStale?[]:definitions} available={canEditRules} close={()=>{setRulesOpen(false);rulesOpener.current?.focus();}}/>}
    {manualOpen&&account&&plugin&&<ManualFoldersPanel client={client} account={account} plugin={plugin} close={()=>{setManualOpen(false);manualOpener.current?.focus();}}/>}
    {target && targetOrigin?.plugin && targetOrigin.account && !error && <ChatFlagsPanel key={threadId(target.thread)} client={client} row={target}
      account={targetOrigin.account} plugin={targetOrigin.plugin} localFolders={local.definitions} exportAvailable={mediaAccess?.saveCopy === true}
      wallpaperFileAvailable={inventory?.composerAccess?.chooseFile === true} close={() => {
        setMenu(null);
        if (opener.current?.isConnected) opener.current.focus(); else searchInput.current?.focus();
      }} />}
  </section>;
}
