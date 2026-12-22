import { ChatActivityProvider } from "./components/ChatActivity";
import { AccountPrivacyPanel, hasAccountControls, privacyAvailable } from "./components/accounts/AccountPrivacyPanel";
import { AccountMoreActions } from "./components/accounts/AccountMoreActions";
import { AppLockBoundary,AppLockButton } from "./components/AppLock";
import { AccountSignOutPanel,accountSignOutAvailable } from "./components/accounts/AccountSignOutPanel";
import { accountSignOutHasAttempts } from "./components/accounts/accountSignOut";
import { accountSignOutSupported } from "./core/accountSignOut";
import { PinnedOrderPanel,pinnedOrderAvailable } from "./components/accounts/PinnedOrderPanel";
import { pinnedSupported } from "./core/pinnedOrder";
import { prepareCreatedGroupNavigation } from "./components/groups/groupCreate";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Clapperboard, History, Layers, LogIn, LogOut, MessagesSquare, MonitorSmartphone, Pin, Plus, Search, Settings, Shield, Smile, Sticker, UserRound, UserRoundX } from "lucide-react";
import type { AccountSummary, ChatSummary, CoreChange, CoreClient, TopicSummary, ThreadKey } from "./core";
import { ChatListPane, initials } from "./components/ChatListPane";
import { ThreadPane } from "./components/ThreadPane";
import { PersistentAudioBar } from "./components/thread/PersistentAudioBar";
import { persistentAudio } from "./components/thread/persistentAudio";
import type { AutomaticReadIntent } from "./components/thread/openRead";
import { conversationReadSupport } from "./core/conversationRead";
import { Composer } from "./components/Composer";
import { GlobalSearchPanel } from "./components/GlobalSearchPanel";
import type { GlobalDestination } from "./components/globalSearch";
import { useSnapshot } from "./components/useSnapshot";
import { AddAccount, EditSettings } from "./components/accounts/AccountSettings";
import { SignIn, supportsSignIn } from "./components/accounts/SignIn";
import { ProfileCard, profileAvailable } from "./components/profiles/ProfileCard";
import { BlockedUsersPanel } from "./components/profiles/BlockedUsersPanel";
import { ContactLookupPanel,lookupAvailable } from "./components/profiles/ContactLookupPanel";
import { AccountSessionsPanel,sessionsAvailable } from "./components/accounts/AccountSessionsPanel";
import { stickerCapability } from "./components/accounts/stickerChoices";
import { StickerPacksPanel,packsAvailable } from "./components/accounts/StickerPacksPanel";
import { SavedGifsPanel, savedGifsAvailable } from "./components/accounts/SavedGifsPanel";
import { EmojiPacksPanel, emojiMediaAvailable } from "./components/accounts/EmojiMediaPanel";
import { emojiSupported } from "./core/emojiMedia";
import { savedGifsSupported } from "./core/savedGifs";
import { StickerReceiptHistoryPanel } from "./components/accounts/StickerReceiptHistoryPanel";
import { StickerChoicesPanel,stickersAvailable } from "./components/accounts/StickerChoicesPanel";
import { TopicPicker } from "./components/thread/TopicPicker";
import { topicChat, validTopic, watchSelectedTopic } from "./components/thread/topics";
import { failureCode, threadId } from "./components/thread/shared";
import { useLocale,type MessageKey } from "./i18n";
import { PreferencesProvider,useAppPreferences,useStreamerMode } from "./preferences/PreferencesProvider";
import { GhostModeShortcut, hasGhostMode } from "./preferences/GhostModeControl";
import { AppSettings } from "./preferences/AppSettings";
import "./components/accounts/accounts.css";

type AccountPanel = { kind: "add" } | { kind: "settings" | "auth" | "profile" | "blocked" | "lookup" | "sessions" | "privacy" | "accountSignOut" | "pinnedOrder" | "stickers" | "packs" | "savedGifs" | "emojiMedia" | "stickerHistory"; id: string };
const anyChange = (change: CoreChange) => change.kind !== "chatWallpaperChanged" && change.kind !== "incomingReadTarget" && change.kind !== "preferences" && change.kind !== "ghostMode" && change.kind !== "profileInvalidated" && change.kind !== "chatInvalidated" && change.kind !== "pinnedOrderInvalidated" && change.kind !== "folderRulesInvalidated" && change.kind !== "accountSignOutInvalidated" && change.kind !== "accountSignOutStarted" && change.kind !== "relationshipCategories" && change.kind !== "localFolders" && change.kind !== "chatActivity" && change.kind !== "localActivityChanged" && change.kind !== "accountActivityReset" && change.kind !== "accountVoiceCaptureReset";

function accountStatus(account: AccountSummary) {
  if (!account.enabled) return "Disabled";
  if (account.reconnecting) return "Reconnecting";
  if (account.phase !== "running") return account.phase;
  return account.state || account.phase;
}

function pluginColor(color: string | null | undefined) {
  return color && /^#[\da-f]{6}$/i.test(color) ? color : undefined;
}

export function App(props: {client:CoreClient;missingToken?:boolean}) {
  return <AppLockBoundary client={props.client}><PreferencesProvider client={props.client}><Application {...props}/></PreferencesProvider></AppLockBoundary>;
}
const statusKeys:Record<string,MessageKey>={Disabled:"Disabled",Reconnecting:"Reconnecting",connected:"connected",connecting:"connecting",disconnected:"disconnected",
  auth_required:"auth_required",unavailable:"unavailable",error:"error",stopped:"stopped",starting:"starting",stopping:"stopping",running:"running"};
function Application({ client, missingToken = false }: { client: CoreClient; missingToken?: boolean }) {
  const {t,renderNotice}=useLocale();const {store:preferences,state:preferencesState}=useAppPreferences();
  const streamerMode = useStreamerMode();
  const statusLabel=(value:string)=>t(Object.hasOwn(statusKeys,value)?statusKeys[value]:"Status unavailable");
  const [storageUnavailable, setStorageUnavailable] = useState(false);
  const failed = useCallback((cause: unknown) => {
    if (cause !== null && typeof cause === "object" && "code" in cause && cause.code === "unavailable"
      && "reason" in cause && cause.reason === "storageUnavailable") setStorageUnavailable(true);
  }, []);
  const read = useCallback(() => client.inventory({}), [client]);
  const { data: inventory, error, retry } = useSnapshot(client, read, anyChange, failed);
  const audioPlayer = useMemo(() => persistentAudio(client), [client]);
  useLayoutEffect(() => {
    audioPlayer.setInventory(error || storageUnavailable ? null : inventory ?? null);
  }, [audioPlayer, inventory, error, storageUnavailable]);
  useLayoutEffect(() => () => audioPlayer.setWatching(false), [audioPlayer]);
  const [chosenAccount, setChosenAccount] = useState<string | null>(null);
  const [selection, setSelection] = useState<ChatSummary | null>(null);
  const [selectedTopic, setSelectedTopic] = useState<TopicSummary | null>(null);
  const [topicChecked, setTopicChecked] = useState(false);
  const [topicNotice, setTopicNotice] = useState("");
  const [topicAttempt, setTopicAttempt] = useState(0);
  const [topicsOpen, setTopicsOpen] = useState(false);
  const [showThread, setShowThread] = useState(false);
  const historyDropSurface = useRef<HTMLDivElement>(null);
  const dismissThreadEscape = useRef<(() => boolean) | null>(null);
  const dismissComposerEscape = useRef<(() => boolean) | null>(null);
  const [panel, setPanel] = useState<AccountPanel | null>(null);
  const [globalSearchOpen, setGlobalSearchOpen] = useState(false);
  const [globalFocus, setGlobalFocus] = useState<GlobalDestination | null>(null);
  const [openRead, setOpenRead] = useState<AutomaticReadIntent | null>(null);
  const originalOpen = useRef<AutomaticReadIntent | null>(null);
  const automaticNavigation = useRef(0);
  const [automaticEpoch, setAutomaticEpoch] = useState(0);
  const cancelOpenRead = useCallback(() => {
    if (originalOpen.current) originalOpen.current.cancelled = true;
    originalOpen.current = null;
    setOpenRead(null);
    setAutomaticEpoch(++automaticNavigation.current);
  }, []);
  const searchButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    let disposed = false;
    let unsubscribe: (() => void) | undefined;
    setStorageUnavailable(false);
    void client.subscribe(change => {
      if (!disposed) audioPlayer.observe(change);
      if (!disposed && change.kind === "storageUnavailable") setStorageUnavailable(true);
      if (!disposed && (change.kind === "reset" || change.kind === "historyClear" || change.kind === "inventory")) {
        setGlobalFocus(current => change.kind !== "historyClear"
          || current?.parent.thread.accountId === change.accountId && current.parent.thread.chatId === change.chatId ? null : current);
      }
    }).then(stop => {
      if (disposed) stop();
      else { unsubscribe = stop; audioPlayer.setWatching(true); }
    }).catch(() => {});
    return () => { disposed = true; unsubscribe?.(); };
  }, [client, audioPlayer]);
  const [notificationTarget, setNotificationTarget] = useState<{thread: ThreadKey; compose: boolean} | null>(null);
  const [notificationCompose, setNotificationCompose] = useState<ThreadKey | null>(null);
  useEffect(()=>{
    let active=true;let stop:(()=>void)|undefined;
    if(client.onNotificationOpen)void client.onNotificationOpen((thread, compose = false)=>{
      if(active){
        cancelOpenRead();
        setChosenAccount(thread.accountId);
        setNotificationTarget({ thread, compose });
        setNotificationCompose(null);
        setPanel(null);
        if (compose) setGlobalSearchOpen(false);
      }
    }).then(unsubscribe=>{if(active)stop=unsubscribe;else unsubscribe();}).catch(()=>{});
    return()=>{active=false;stop?.();};
  },[client,cancelOpenRead]);
  const closePanel = useCallback(() => setPanel(null), []);
  const account = inventory?.accounts.find(a => a.accountId === chosenAccount) ?? inventory?.accounts[0];
  const accountId = account?.accountId ?? null;
  const activeAccount=useRef(accountId);activeAccount.current=accountId;
  const platform = inventory?.plugins.find(p => p.pluginId === account?.pluginId);
  const activityAccountId = !error && account?.enabled === true && account.phase === "running"
    && account.state === "connected" && !account.reconnecting && platform?.phase === "running" ? account.accountId : null;
  const parent = selection?.thread.accountId === accountId ? selection : null;
  const hasTopics = parent?.kind === "group" && parent.isForum === true && typeof client.listChatTopics === "function" && typeof client.getChatTopic === "function";
  const topic = hasTopics && selectedTopic && validTopic(selectedTopic,parent.thread) ? selectedTopic : null;
  const topicKey = topic ? threadId(topic.thread) : "";
  const chat = parent && topic ? topicChat(parent,topic,topicChecked) : parent;
  const preferenceCurrent = useCallback(() => {
    const current = preferences.snapshot();
    return current.ready && !current.open && current.committed?.preferences.markReadOnOpen === true;
  }, [preferences]);
  const checkAutomaticRead = useCallback(() => automaticNavigation.current === automaticEpoch && preferenceCurrent(), [automaticEpoch, preferenceCurrent]);
  const automaticVisible = !error && !storageUnavailable && showThread && !panel && !topicsOpen && !globalSearchOpen
    && !globalFocus && !notificationTarget && !preferencesState.open && preferencesState.ready
    && preferencesState.committed?.preferences.markReadOnOpen === true;
  const originalThreadVisible = automaticVisible && !!chat && !!openRead && threadId(chat.thread) === threadId(openRead.thread);
  useLayoutEffect(() => {
    if (openRead && !originalThreadVisible) openRead.cancelled = true;
  }, [openRead, originalThreadVisible]);

  function armOpenRead(row: ChatSummary) {
    if (showThread && chat && threadId(chat.thread) === threadId(row.thread)) return;
    if (activityAccountId !== row.thread.accountId || !conversationReadSupport(row, account, platform)
      || typeof client.markConversationRead !== "function" || typeof client.getGhostMode !== "function") return;
    if (row.unreadCount <= 0 && row.markedUnread !== true) return;
    if (!preferenceCurrent() || document.visibilityState !== "visible" || !document.hasFocus()) return;
    const epoch = automaticNavigation.current;
    const intent: AutomaticReadIntent = { thread: { ...row.thread }, trigger: "open",
      preferenceCurrent: () => automaticNavigation.current === epoch && preferenceCurrent(), used: false, cancelled: false };
    originalOpen.current = intent;
    setOpenRead(intent);
  }

  const recordingAvailable = !error && showThread && inventory?.composerAccess?.importFile === true && !panel && !topicsOpen && !globalSearchOpen;
  const remoteTopics = hasTopics && account?.enabled === true && account.phase === "running" && account.state === "connected"
    && !account.reconnecting && platform?.phase === "running" && platform.capabilities?.topics === true;
  useEffect(() => {
    if (!topic) { setTopicChecked(false); return; }
    return watchSelectedTopic(client,topic.thread,value=>{setSelectedTopic(value);setTopicChecked(true);setTopicNotice("");},cause=>{
      setTopicChecked(false);
      if (failureCode(cause) === "not_found" || failureCode(cause) === "unsupported") {setSelectedTopic(null);setTopicNotice("The topic is unavailable. Showing the whole chat.");}
      else setTopicNotice("Could not verify this cached topic. Recheck before sending.");
    },()=>{setTopicChecked(false);setTopicNotice("Checking cached topic…");});
  },[client,topicKey,topicAttempt]);
  useEffect(() => { if (!hasTopics) {setSelectedTopic(null);setTopicsOpen(false);setTopicNotice("");} },[hasTopics]);
  const status = account ? accountStatus(account) : "";
  useEffect(() => {
    setChosenAccount(accountId);
    cancelOpenRead();
    setSelectedTopic(current => current?.thread.accountId === accountId ? current : null);
    setGlobalFocus(current => current?.parent.thread.accountId === accountId ? current : null);
    setTopicsOpen(false); setTopicNotice("");
    setPanel(open => open && open.kind !== "add" && open.id !== accountId ? null : open);
    setSelection(prev => prev?.thread.accountId === accountId ? prev : null);
  }, [accountId, cancelOpenRead]);
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || document.querySelector("dialog[open]")) return;
      const plainEscape = event.key === "Escape" && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
      if (plainEscape) {
        if (event.repeat || panel || globalSearchOpen || topicsOpen || preferencesState.open
          || document.querySelector('[role="dialog"]')) return;
        if (dismissThreadEscape.current?.() || dismissComposerEscape.current?.()) {
          event.preventDefault();
          return;
        }
        if (!client.escapeToTray) return;
      }
      const closeChat = event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && event.key.toLowerCase() === "w";
      if ((closeChat || plainEscape) && chat) {
        event.preventDefault();
        cancelOpenRead();
        setSelection(null);
        setSelectedTopic(null);
        setTopicsOpen(false);
        setTopicNotice("");
        setGlobalFocus(null);
        setShowThread(false);
        return;
      }
      if (plainEscape && !storageUnavailable && preferencesState.ready && preferencesState.committed?.preferences.tray?.escapeToTray) {
        event.preventDefault();
        void client.escapeToTray?.().catch(() => {});
        return;
      }
      if ((event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && event.key === ",") {
        event.preventDefault();
        if (!event.repeat) preferences.open();
        return;
      }
      if (event.ctrlKey && event.shiftKey && !event.altKey && !event.metaKey && event.key.toLowerCase() === "s") {
        event.preventDefault();
        if (!event.repeat) preferences.toggleStreamer();
        return;
      }
      const key = event.key.toLowerCase();
      const findWithoutChat = key === "f" && !event.shiftKey && !chat;
      if (!(event.ctrlKey || event.metaKey) || event.altKey || (key !== "k" && !findWithoutChat)) return;
      event.preventDefault();
      if (client.searchAll) { setGlobalSearchOpen(true); return; }
      setShowThread(false);
      requestAnimationFrame(() => document.getElementById("chat-filter")?.focus());
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [client, preferences, chat, cancelOpenRead, panel, globalSearchOpen, topicsOpen, preferencesState, storageUnavailable]);
  const reconcile = useCallback((rows: ChatSummary[]) => {
    setSelection(prev => {
      if (!prev || prev.thread.accountId !== accountId) return prev;
      return rows.find(r => r.thread.accountId === accountId && r.thread.chatId === prev.thread.chatId &&
        r.thread.topicId === prev.thread.topicId) ?? null;
    });
  }, [accountId]);
  const selectChat = useCallback((row: ChatSummary) => {
    cancelOpenRead();
    setGlobalFocus(null);
    setNotificationTarget(null);
    setNotificationCompose(null);
    setSelection(row);
    setSelectedTopic(null); setTopicsOpen(false); setTopicNotice("");
    setShowThread(true);
  }, [cancelOpenRead]);

  function openChatFromList(row: ChatSummary) {
    const switchingAccount = row.thread.accountId !== accountId;
    if (switchingAccount) {
      if (!inventory?.accounts.some(origin => origin.accountId === row.thread.accountId)) return;
      setChosenAccount(row.thread.accountId);
    }
    selectChat(row);
    if (!switchingAccount) armOpenRead(row);
  }

  function showGlobalHit(destination: GlobalDestination) {
    setChosenAccount(destination.parent.thread.accountId);
    selectChat(destination.parent);
    setSelectedTopic(destination.topic);
    setTopicChecked(destination.topic !== null);
    setGlobalFocus(destination);
    setGlobalSearchOpen(false);
  }
  useEffect(()=>{
    if (!notificationTarget) return;
    const { thread: target, compose } = notificationTarget;
    if(accountId!==target.accountId||storageUnavailable)return;
    let active=true;
    void (async()=>{
      try {
        const rows=await client.listChats({accountId:target.accountId,archived:null});
        const row=rows.find(item=>item.thread.accountId===target.accountId&&item.thread.chatId===target.chatId&&item.thread.topicId===null);
        if(!active||!row)return;
        let selected:TopicSummary|null=null;
        if(target.topicId!==null&&client.getChatTopic)selected=await client.getChatTopic({thread:target});
        if (!active || compose && target.topicId !== null && !validTopic(selected, target, target.topicId)) return;
        selectChat(row);setSelectedTopic(selected);setTopicChecked(selected!==null);setShowThread(true);
        if (compose) setNotificationCompose(target);
      } catch {}
      finally {if(active)setNotificationTarget(null);}
    })();
    return()=>{active=false;};
  },[client,notificationTarget,accountId,storageUnavailable,selectChat]);
  useEffect(() => {
    if (notificationCompose && (!showThread || !chat || threadId(chat.thread) !== threadId(notificationCompose))) {
      setNotificationCompose(null);
    }
  }, [chat, showThread, notificationCompose]);

  if (storageUnavailable) return <main className="hub">
    <header className="app-bar"><div className="app-name"><MessagesSquare size={23} aria-hidden="true" />{t("Contact Hub")}</div></header>
    <section className="storage-failure" role="alert">
      <h1>{t("Storage is unavailable")}</h1>
      <p>{t("Contact Hub stopped after a storage error. Close and reopen the app to continue.")}</p>
      <p>{t("Files will not be sent again automatically.")}</p>
    </section>
  </main>;

  return <main className="hub" data-thread-open={!!chat && showThread}>
    <PersistentAudioBar player={audioPlayer} show={() => {
      const navigation = automaticNavigation.current;
      void audioPlayer.show(() => navigation === automaticNavigation.current, showGlobalHit);
    }} />
    <ChatActivityProvider client={client} accountId={activityAccountId} source={platform?.pluginId}>
    <div className="workspace">
      <header className="app-bar">
        <div className="app-name" title={t("Contact Hub")}><MessagesSquare size={20} aria-hidden="true" /><span>{t("Contact Hub")}</span></div>
        <div className="app-bar-tools">{account && <div className="bar-status" role="status"><span className="status-dot" data-online={!error && status.toLowerCase() === "connected"} /><span>{error ? t("Core offline") : statusLabel(status)}</span></div>}
          {client.searchAll && <button type="button" ref={searchButton} className="app-settings-button" title={t("Search messages")} aria-label={t("Search messages")} onClick={() => setGlobalSearchOpen(true)}>
            <Search size={18}/><span>{t("Search messages")}</span></button>}
          <AppLockButton/><button type="button" className="app-settings-button" title={t("App settings")} aria-label={t("App settings")} onClick={preferences.open}><Settings size={18}/><span>{t("App settings")}</span></button></div>
      </header>
      <nav className="account-rail" aria-label={t("Accounts")}>
        <div className="account-list">{inventory?.accounts.map(a => {
          const plugin = inventory.plugins.find(p => p.pluginId === a.pluginId);
          const name = a.label || a.accountId;
          const current = a.accountId === accountId;
          const state = accountStatus(a);
          return <button key={a.accountId} aria-pressed={current} className="account-button"
            aria-label={`${name}, ${plugin?.name || a.pluginId}, ${statusLabel(state)}`}
            title={`${name} · ${plugin?.name || a.pluginId} · ${statusLabel(state)}`}
            onClick={() => {
              if (!current) {
                setChosenAccount(a.accountId);
                setSelection(null); setSelectedTopic(null); setTopicsOpen(false); setTopicNotice("");
              }
              cancelOpenRead();
              setNotificationTarget(null);
              setNotificationCompose(null);
              setShowThread(false);
            }}>
            <span className="account-avatar" style={{ color: pluginColor(plugin?.brandColor) }}>{initials(name)}
              <i className="status-dot" data-online={!error && state.toLowerCase() === "connected"} />
            </span><span className="rail-account-name">{name}</span>
          </button>;
        })}</div>
        <div className="account-tools">
          <button disabled={!inventory || !!error} onClick={() => setPanel({ kind: "add" })} title={t("Add account")} aria-label={t("Add account")}><Plus size={18} />{t("Add")}</button>
          {account && platform && <>
            <button disabled={!!error} onClick={() => setPanel({ kind: "settings", id: account.accountId })} title={t("Account settings")} aria-label={t("Account settings")}>
              <Settings size={17} />{t("Settings")}</button>
            {platform.capabilities?.profile === true && typeof client.getOwnProfile === "function" &&
              <button disabled={!!error || !profileAvailable(account, platform, "profile")}
                onClick={() => setPanel({ kind: "profile", id: account.accountId })} title={t("My profile")} aria-label={t("My profile")}><UserRound size={17} />{t("Profile")}</button>}
            {account.enabled && account.phase === "running" && account.state === "auth_required" && supportsSignIn(platform) &&
              <button disabled={!!error} aria-label={t("Sign in")} title={t("Sign in")} onClick={() => setPanel({ kind: "auth", id: account.accountId })}><LogIn size={17} />{t("Sign in")}</button>}
          </>}
          {account && <AccountMoreActions key={account.accountId}>
            {platform?.capabilities?.blocked===true&&typeof client.listBlockedUsers==="function"&&<button disabled={!!error||!profileAvailable(account,platform,"blocked")}
              onClick={()=>setPanel({kind:"blocked",id:account.accountId})} aria-label={t("Blocked users")}><UserRoundX size={17} aria-hidden="true"/>{t("Blocked users")}</button>}
            {(platform?.capabilities?.["lookup.username"]===true||platform?.capabilities?.["lookup.phone"]===true)&&<button
              disabled={!!error||!lookupAvailable(account,platform,"username")&&!lookupAvailable(account,platform,"phone")}
              onClick={()=>setPanel({kind:"lookup",id:account.accountId})} aria-label={t("Find a user or chat")}><Search size={17} aria-hidden="true"/>{t("Find")}</button>}
            {platform&&pinnedSupported(platform)&&<button disabled={!!error||!pinnedOrderAvailable(account,platform)} onClick={()=>setPanel({kind:"pinnedOrder",id:account.accountId})} aria-label={t("Order Telegram pinned chats")}><Pin size={17} aria-hidden="true"/>{t("Order Telegram pinned chats")}</button>}
            {platform&&hasAccountControls(client, platform) &&
              <button disabled={!!error || !privacyAvailable(account, platform)} onClick={() => setPanel({kind:"privacy", id:account.accountId})}>
                <Shield size={17}/>{t("Privacy and security")}</button>}
            {platform?.capabilities?.sessions===true&&<button disabled={!!error||!sessionsAvailable(account,platform)}
              onClick={()=>setPanel({kind:"sessions",id:account.accountId})} aria-label={t("Sessions")}><MonitorSmartphone size={17} aria-hidden="true"/>{t("Sessions")}</button>}
            {platform&&(stickerCapability(platform,"stickers")||stickerCapability(platform,"stickers.favorites"))&&typeof client.listStickerChoices==="function"&&<button disabled={!!error||!stickersAvailable(account,platform)}
              onClick={()=>setPanel({kind:"stickers",id:account.accountId})} aria-label={t("Stickers")}><Sticker size={17} aria-hidden="true"/>{t("Stickers")}</button>}
            {platform&&(stickerCapability(platform,"stickers")||stickerCapability(platform,"stickers.search"))&&typeof client.listInstalledStickerPacks==="function"&&typeof client.getStickerPackChoices==="function"&&<button disabled={!!error||!packsAvailable(account,platform)}
              onClick={()=>setPanel({kind:"packs",id:account.accountId})} aria-label={t("Sticker packs")}><Layers size={17} aria-hidden="true"/>{t("Sticker packs")}</button>}
            {platform&&savedGifsSupported(platform) && typeof client.listSavedGifs === "function" && typeof client.openSavedGif === "function" &&
              <button disabled={!!error || !savedGifsAvailable(account, platform)} onClick={() => setPanel({kind:"savedGifs", id:account.accountId})}>
                <Clapperboard size={17} aria-hidden="true"/>{t("Saved GIFs")}</button>}
            {platform&&((emojiSupported(platform, "custom_emoji") && !!client.listEmojiPacks && !!client.openEmojiPack)
              || (emojiSupported(platform, "emoji.animated") && !!client.openEmojiMedia && !!client.cachedMediaSource)) &&
              <button disabled={!!error || !emojiMediaAvailable(account, platform)} onClick={() => setPanel({kind:"emojiMedia", id:account.accountId})}>
                <Smile size={17} aria-hidden="true"/>{t("Telegram emoji")}</button>}
            {typeof client.listStickerSendReceipts==="function"&&<button disabled={!!error} onClick={()=>setPanel({kind:"stickerHistory",id:account.accountId})} aria-label={t("Past sticker attempts")}><History size={17} aria-hidden="true"/>{t("Past sticker attempts")}</button>}
            {(accountSignOutSupported(platform)||accountSignOutHasAttempts(client,account.accountId))&&<button className="account-action-danger" disabled={!!error&&!accountSignOutHasAttempts(client,account.accountId)} onClick={()=>setPanel({kind:"accountSignOut",id:account.accountId})}><LogOut size={17} aria-hidden="true"/>{t("Sign out this Telegram session")}</button>}
          </AccountMoreActions>}
        </div>
      </nav>
      <div className="chat-column">
        {error && <div className="pane-error" role="status"><span>{missingToken ? t("Open the development URL with its #token fragment to connect.") : t("Could not connect to the core.")}</span>
          {!missingToken && <button onClick={retry}>{t("Retry")}</button>}</div>}
        {!inventory && !error ? <div className="pane-message" role="status">{t("Loading accounts…")}</div>
          : <ChatListPane account={error ? null : account} plugin={platform} mediaAccess={inventory?.mediaAccess} inventory={inventory} localAvailable={!error} client={client} accountId={accountId} selectedThread={chat?.thread ?? null}
              accountName={account?.label || accountId || undefined} platformName={platform?.name} platformColor={pluginColor(platform?.brandColor)}
              onSnapshot={reconcile} onSelectChat={openChatFromList} prepareOpenThread={thread=>prepareCreatedGroupNavigation(client,thread,()=>activeAccount.current===thread.accountId,selectChat)} />}
      </div>
      <div className="thread-column">
        {hasTopics && <nav className="topic-navigation" aria-label={t("Forum navigation")}>
          <button type="button" onClick={()=>setTopicsOpen(true)}>{t("Topics")}</button>
          {topic && <><button type="button" onClick={()=>{setSelectedTopic(null);setTopicNotice("");}}>{t("Whole chat")}</button>
            <span dir="auto">{parent?.title||t("Forum")} · {topic.title||t("Unnamed topic")}{topic.closed?" · "+t("Closed"):""}</span></>}
        </nav>}
        {topicNotice && <div className="thread-status" role="status"><span>{renderNotice(topicNotice)}</span>
          {topic && <button type="button" onClick={()=>setTopicAttempt(value=>value+1)}>{t("Recheck topic")}</button>}</div>}
        <ThreadPane onBack={() => { cancelOpenRead(); setShowThread(false); }} client={client} audioPlayer={audioPlayer} chat={chat} plugin={platform} account={account} mediaAccess={inventory?.mediaAccess}
          historyDropSurface={historyDropSurface}
          dismissEscape={dismissThreadEscape}
          batchForward={!error && inventory?.composerAccess?.batchForward === true}
          readOnOpen={originalThreadVisible ? openRead : null}
          automaticRead={automaticVisible ? checkAutomaticRead : null}
          unreadAttention={!error && showThread && inventory?.composerAccess?.unreadAttention === true
            && !panel && !topicsOpen && !globalSearchOpen}
          servicePins={!error && showThread && !panel && !topicsOpen && !globalSearchOpen && !preferencesState.open
            ? inventory?.composerAccess?.servicePin === true ? "original" : "cached" : null}
          focusedPage={globalFocus && chat && threadId(globalFocus.topic?.thread ?? globalFocus.parent.thread) === threadId(chat.thread)
            ? globalFocus.page : null} />
        <Composer client={client} chat={chat} account={account} plugin={platform}
          dismissEscape={dismissComposerEscape}
          focusFromNotification={showThread && !panel && !topicsOpen && !globalSearchOpen && !preferencesState.open
            && chat && notificationCompose && threadId(chat.thread) === threadId(notificationCompose)
            ? () => setNotificationCompose(null) : undefined}
          historyDropSurface={historyDropSurface}
          silentText={!error && inventory?.composerAccess?.silentText === true}
          scheduleText={!error && inventory?.composerAccess?.scheduleText === true}
          importFile={!error && inventory?.composerAccess?.importFile === true}
          voiceUpload={recordingAvailable && inventory?.composerAccess.voiceUpload === true}
          videoNoteUpload={recordingAvailable && inventory?.composerAccess.videoNoteUpload === true} />
      </div>
    </div>
    </ChatActivityProvider>
    {globalSearchOpen && <GlobalSearchPanel client={client} accounts={inventory?.accounts ?? []} masked={streamerMode} select={showGlobalHit}
      close={() => { setGlobalSearchOpen(false); requestAnimationFrame(() => searchButton.current?.focus()); }} />}
    {hasGhostMode(client) && <GhostModeShortcut client={client}/>}
    <AppSettings client={client}/>
    {topicsOpen && hasTopics && parent && <TopicPicker key={threadId(parent.thread)} client={client} thread={{...parent.thread,topicId:null}}
      account={account} plugin={platform} title={parent.title} remoteAvailable={remoteTopics} close={()=>setTopicsOpen(false)}
      whole={()=>{setSelectedTopic(null);setTopicNotice("");setTopicsOpen(false);}}
      select={(value, fromPicker)=>{
        cancelOpenRead();
        setSelectedTopic(value);setTopicChecked(false);setTopicNotice("Checking cached topic…");
        setTopicAttempt(attempt=>attempt+1);setTopicsOpen(false);setShowThread(true);
        if (fromPicker && parent) armOpenRead(topicChat(parent, value, false));
      }} />}
    {panel?.kind === "add" && inventory && <AddAccount client={client} plugins={inventory.plugins} close={closePanel}
      added={id => { setChosenAccount(id); setSelection(null); setShowThread(false); closePanel(); retry(); }} />}
    {account && platform && panel?.kind === "settings" && panel.id === accountId &&
      <EditSettings key={`settings:${accountId}`} client={client} account={account} plugin={platform} close={closePanel} />}
    {account && platform && panel?.kind === "profile" && panel.id === accountId &&
      <ProfileCard key={`profile:${accountId}`} client={client} target={{ kind: "own", accountId: account.accountId }} account={account} plugin={platform}
        available={!error && profileAvailable(account, platform, "profile")} close={closePanel} />}
    {account&&platform&&<BlockedUsersPanel key={`blocked:${accountId}`} client={client} account={account} plugin={platform}
      visible={panel?.kind==="blocked"&&panel.id===accountId} available={!error&&profileAvailable(account,platform,"blocked")} close={closePanel}/>}
    {account&&platform&&panel?.kind==="lookup"&&panel.id===accountId&&<ContactLookupPanel key={`lookup:${accountId}`} client={client} account={account} plugin={platform}
      available={!error} close={closePanel}/>}
    {account&&platform&&panel?.kind==="accountSignOut"&&panel.id===accountId&&<AccountSignOutPanel key={`accountSignOut:${accountId}`} client={client} account={account} available={!error&&accountSignOutAvailable(account,platform)} close={closePanel}/>}
    {account&&platform&&panel?.kind==="pinnedOrder"&&panel.id===accountId&&<PinnedOrderPanel key={`pinnedOrder:${accountId}`} client={client} account={account} available={!error&&pinnedOrderAvailable(account,platform)} close={closePanel}/>}
    {account && platform && panel?.kind === "privacy" && panel.id === accountId &&
      <AccountPrivacyPanel key={`privacy:${accountId}`} client={client} account={account} plugin={platform}
        available={!error && privacyAvailable(account, platform)} close={closePanel}/>}
    {account&&platform&&panel?.kind==="sessions"&&panel.id===accountId&&<AccountSessionsPanel key={`sessions:${accountId}`} client={client} account={account} plugin={platform}
      available={!error&&sessionsAvailable(account,platform)} close={closePanel}/>}
    {account&&platform&&panel?.kind==="stickers"&&panel.id===accountId&&<StickerChoicesPanel key={`stickers:${accountId}`} client={client} account={account} plugin={platform}
      available={!error&&stickersAvailable(account,platform)} close={closePanel}/>}
    {account&&platform&&panel?.kind==="packs"&&panel.id===accountId&&<StickerPacksPanel key={`packs:${accountId}`} client={client} account={account} plugin={platform}
      available={!error&&packsAvailable(account,platform)} close={closePanel}/>}
    {account && platform && panel?.kind === "savedGifs" && panel.id === accountId &&
      <SavedGifsPanel key={`savedGifs:${accountId}`} client={client} account={account}
        available={!error && savedGifsAvailable(account, platform)} searchEnabled={platform.capabilities?.["gifs.search"] === true} close={closePanel}/>}
    {account && platform && panel?.kind === "emojiMedia" && panel.id === accountId &&
      <EmojiPacksPanel key={`emojiMedia:${accountId}`} client={client} account={account} plugin={platform}
        available={!error && emojiMediaAvailable(account, platform)} close={closePanel}/>}
    {account&&panel?.kind==="stickerHistory"&&panel.id===accountId&&<StickerReceiptHistoryPanel key={`stickerHistory:${accountId}`} client={client} account={account}
      available={!error} close={closePanel}/>}
    {account && platform && panel?.kind === "auth" && panel.id === accountId &&
      <SignIn key={`auth:${accountId}`} client={client} account={account} plugin={platform} close={closePanel} />}
  </main>;
}
