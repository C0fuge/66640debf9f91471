import { Layers, Sticker } from "lucide-react";
import { createPortal } from "react-dom";
import { useCallback,useEffect,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary,ReplySelection,StickerChoice,StickerSendIntent,StickerSendReceipt,StickerSendTarget } from "../../core";
import { useLocale } from "../../i18n";
import { StickerPacksPanel,packsAvailable } from "../accounts/StickerPacksPanel";
import { StickerChoicesPanel,stickersAvailable } from "../accounts/StickerChoicesPanel";
import { stickerCapability } from "../accounts/stickerChoices";
import { failureText,threadId } from "../thread/shared";
import { sendTargetKey,stickerIntent,stickerSends,type StickerSendRecord } from "./stickerSends";
import "./sticker-send.css";

const receiptText:Record<StickerSendReceipt["status"],string>={pending:"One sticker admission is still pending.",queued:"Sticker attempt admitted. Delivery is not yet confirmed.",sending:"One sticker send attempt is in progress.",
  sent:"Sticker send confirmed.",refused:"Sticker send was refused before dispatch.",unknown:"The sticker may have been sent. Check the original receipt; do not send it again."};
function Receipt({record,checking,check,canCheck}:{record:StickerSendRecord;checking:boolean;check:()=>void;canCheck:boolean}){
  const {t,renderNotice}=useLocale(),message=record.receipt?receiptText[record.receipt.status]:record.phase==="submitting"?"Submitting one sticker attempt…":record.phase==="refused"?"The sticker admission was refused.":"The sticker may have been sent. Check the original receipt; do not send it again.";return <section className="sticker-send-receipt" aria-label={t("Sticker send receipt")}>
    <h3>{t(record.historical?"Previous sticker send receipt":"Sticker send receipt")}</h3>
    <p dir="auto">{record.label||t("Selected conversation")}</p><p dir="auto">{record.item.emoji||t("Sticker without an emoji label")}</p><p role="status">{renderNotice(message)}</p>
    {record.notice&&record.notice!==message&&<p role="status">{renderNotice(record.notice)}</p>}
    <button type="button" disabled={!canCheck||checking} onClick={check}>{t(checking?"Checking sticker receipt…":"Check sticker status")}</button>
  </section>;
}
type Selection={catalog:"choices"|"packs";target:StickerSendTarget;label:string|null;replyPreview:string|null};
type Confirmation={intent:Readonly<StickerSendIntent>;item:StickerChoice;label:string|null;replyPreview:string|null;current:()=>boolean;previous:()=>void};
export function StickerComposer({client,chat,account,plugin,reply,actions,closeActions,onActivity}:{client:CoreClient;chat:ChatSummary;account:AccountSummary|null|undefined;plugin:PluginSummary|null|undefined;reply:(ReplySelection&{preview:string})|null;actions:HTMLDivElement|null;closeActions:()=>void;onActivity?:(active:boolean)=>void}){
  const {t,renderNotice}=useLocale(),ledger=useMemo(()=>stickerSends(client),[client]),[,render]=useState(0),[selection,setSelection]=useState<Selection|null>(null),[confirmation,setConfirmation]=useState<Confirmation|null>(null),[notice,setNotice]=useState("");
  const [watching,setWatching]=useState(false),[watchFailed,setWatchFailed]=useState(false),origin=useRef(0),mounted=useRef(false),watchingRef=useRef(false);
  const confirmationGroup=useRef<HTMLElement>(null),confirmationCancel=useRef<HTMLButtonElement>(null);
  const target:StickerSendTarget={thread:{...chat.thread},replyTo:reply?{messageId:reply.messageId,rowKey:reply.rowKey,ownerContext:{...reply.ownerContext}}:null};
  const targetKey=sendTargetKey(target),scopeKey=JSON.stringify([targetKey,chat.kind,chat.title,chat.isForum]);
  const sourceAvailable=!!account&&!!plugin&&account.accountId===chat.thread.accountId&&stickersAvailable(account,plugin)&&stickerCapability(plugin,"stickers.send")
    &&typeof client.enqueueSticker==="function"&&typeof client.getStickerAdmission==="function";
  const available=sourceAvailable&&chat.canPost!==false;
  const liveSource=useRef(sourceAvailable),allowed=useRef(available),scope=useRef(scopeKey),state=ledger.snapshot(chat.thread.accountId),records=state.records.filter(record=>threadId(record.intent.thread)===threadId(chat.thread));
  const running=state.records.some(record=>record.receipt&&["pending","queued","sending"].includes(record.receipt.status)),busy=state.busy||running;
  const stickerActive = selection !== null || records.some(record => record.phase === "submitting"
    || record.receipt && ["pending", "queued", "sending"].includes(record.receipt.status));
  useLayoutEffect(() => { onActivity?.(stickerActive); }, [stickerActive, onActivity]);
  const invalidateConfirmation=useCallback(()=>setConfirmation(null),[]);
  useLayoutEffect(()=>{allowed.current=available;if(!available)setConfirmation(null);},[available]);
  // Cached-topic revalidation temporarily sets canPost=false on ordinary data
  // events. It revokes a confirmation, not the descriptive receipt of an already
  // earned attempt. Actual run/capability loss still fences its late adoption.
  useLayoutEffect(()=>{const previous=liveSource.current;liveSource.current=sourceAvailable;if(previous&&!sourceAvailable){++origin.current;ledger.historical(chat.thread.accountId);setConfirmation(null);setSelection(null);}},[sourceAvailable,ledger,chat.thread.accountId]);
  useLayoutEffect(()=>{if(scope.current!==scopeKey){scope.current=scopeKey;setConfirmation(null);setSelection(null);ledger.historical(chat.thread.accountId);}},[scopeKey,ledger,chat.thread.accountId]);
  useLayoutEffect(()=>{
    const group=confirmationGroup.current,cancel=confirmationCancel.current;
    if(!confirmation||!allowed.current||!confirmation.current()||!group?.isConnected||!cancel?.isConnected)return;
    group.scrollIntoView({block:"nearest",inline:"nearest",behavior:"instant"});
    // A long literal destination can exceed the body height. Keep both actions
    // reachable, then focus the safe action without another implicit scroll/send.
    cancel.parentElement?.scrollIntoView({block:"nearest",inline:"nearest",behavior:"instant"});
    cancel.focus({preventScroll:true});
  },[confirmation]);
  useEffect(()=>ledger.subscribe(()=>render(value=>value+1)),[ledger]);
  useEffect(()=>{
    let disposed=false,stop:(()=>void)|undefined;mounted.current=true;watchingRef.current=false;setWatching(false);setWatchFailed(false);
    void(async()=>{try{const unsubscribe=await client.subscribe(change=>{if(disposed)return;
      if(change.kind==="reset"||change.kind==="storageUnavailable"){++origin.current;ledger.historical(chat.thread.accountId);setConfirmation(null);setSelection(null);}
      else if(change.kind==="inventory"||change.kind==="account"&&change.accountId===chat.thread.accountId)setConfirmation(null);
    });if(disposed){unsubscribe();return;}stop=unsubscribe;watchingRef.current=true;setWatching(true);}
    catch{if(!disposed){setWatchFailed(true);watchingRef.current=false;setWatching(false);}}})();
    return()=>{disposed=true;mounted.current=false;watchingRef.current=false;++origin.current;ledger.historical(chat.thread.accountId);stop?.();};
  },[client,ledger,chat.thread.accountId]);
  function open(catalog:"choices"|"packs"){if(!available||!watching||state.busy)return;closeActions();setNotice("");setConfirmation(null);setSelection({catalog,target:structuredClone(target),label:chat.title,replyPreview:reply?.preview??null});}
  function close(){setSelection(null);setConfirmation(null);closeActions();}
  function choose(item:StickerChoice,context:string,current:()=>boolean,previous:()=>void){
    if(!selection||busy||!allowed.current||!current())return;
    try{const requestKey=crypto.randomUUID().replaceAll("-","");setConfirmation({intent:stickerIntent(selection.target,item.stickerId,context,requestKey),item:structuredClone(item),label:selection.label,replyPreview:selection.replyPreview,current,previous});}
    catch{setNotice("Could not prepare a sticker send. No attempt was admitted.");}
  }
  async function submit(){
    const captured=confirmation;if(!captured||busy||!allowed.current||!captured.current())return;
    const epoch=origin.current,originalScope=scope.current;setConfirmation(null);setNotice("");
    try{await ledger.submit(captured.intent,captured.label,captured.item,()=>mounted.current&&watchingRef.current&&allowed.current&&scope.current===originalScope&&captured.current(),
      ()=>mounted.current&&origin.current===epoch,captured.previous);}
    catch(cause){setNotice(typeof cause==="object"&&cause!==null&&"stickerCapacity" in cause?"Too many unresolved sticker attempts. Check earlier receipts before another send.":failureText(cause));}
  }
  async function check(record:StickerSendRecord){if(!watchingRef.current)return;const epoch=origin.current;try{await ledger.check(record,()=>mounted.current&&watchingRef.current&&epoch===origin.current);}catch(cause){setNotice(failureText(cause));}}
  const receipt=records.map(record=><Receipt key={record.intent.requestKey} record={record} checking={state.reading} check={()=>void check(record)} canCheck={watching}/>);
  const Catalog=selection?.catalog==="packs"?StickerPacksPanel:StickerChoicesPanel;
  if(!available&&!records.length&&!state.busy)return null;
  return <div className="composer-stickers">
    {actions&&createPortal(<>
      <button type="button" disabled={!available||!watching||state.busy} onClick={()=>open("choices")}><Sticker size={17} aria-hidden="true" />{t("Choose a sticker to send")}</button>
      {plugin&&(stickerCapability(plugin,"stickers")||stickerCapability(plugin,"stickers.search"))&&typeof client.listInstalledStickerPacks==="function"&&typeof client.getStickerPackChoices==="function"&&<button type="button" disabled={!available||!watching||state.busy} onClick={()=>open("packs")}><Layers size={17} aria-hidden="true" />{t("Choose from sticker packs")}</button>}
    </>,actions)}
    {watchFailed&&<p role="status">{t("Could not watch sticker sends. Reopen this conversation.")}</p>}
    {notice&&<p role="status">{renderNotice(notice)}</p>}{state.busy&&!records.length&&<p role="status">{t("A sticker admission is still pending for this account.")}</p>}
    {!selection&&receipt}
    {selection&&account&&plugin&&<Catalog client={client} account={account} plugin={plugin} available={selection.catalog==="packs"?packsAvailable(account,plugin):stickersAvailable(account,plugin)} close={close}
      send={{target:selection.target,available,busy,invalidate:invalidateConfirmation,choose,content:<>
        {confirmation&&<section ref={confirmationGroup} className="sticker-send-confirmation" role="group" aria-label={t("Confirm sticker send")}>
          <h3>{t("Send this sticker to the selected conversation?")}</h3><p dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
          <p className="sticker-send-destination" dir="auto">{confirmation.label||t("Selected conversation")}</p><p dir="auto">{confirmation.item.emoji||t("Sticker without an emoji label")}</p>
          {confirmation.replyPreview!==null&&<p dir="auto">{t("Reply to message")}: {confirmation.replyPreview}</p>}
          <p>{t("This sends one sticker. Text and file drafts stay unchanged.")}</p>
          <div><button type="button" ref={confirmationCancel} onClick={()=>setConfirmation(null)}>{t("Cancel")}</button><button type="button" disabled={busy||!available||!confirmation.current()} onClick={()=>void submit()}>{t("Confirm sticker send")}</button></div>
        </section>}{receipt}
      </>}}/>}
  </div>;
}
