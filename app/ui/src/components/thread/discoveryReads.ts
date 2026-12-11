import type { BotCommandSource,BotCommandsView,CoreClient,MessageRepliesView,ReplyPreview,ReplySelection,ThreadKey } from "../../core";
import { commentContext } from "../../core/channelComments";
import { isObject } from "../../core/adapters/client";
import { validPinnedPage } from "./pinnedPages";
import { failureText } from "./shared";
const bytes=(value:string)=>new TextEncoder().encode(value).length;
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const id=(value:unknown):value is string=>typeof value==="string"&&!!value&&unicode(value)&&bytes(value)<=256;
export const discoveryProof=(value:unknown):value is string=>typeof value==="string"&&!!value&&unicode(value)&&bytes(value)<=4096;
export const commandAccount=(source:BotCommandSource)=>source.kind==="sender"?source.thread.accountId:source.accountId;
const bounded=(value:unknown)=>{try{return bytes(JSON.stringify(value))<=128*1024;}catch{return false;}};
const sameThread=(value:unknown,thread:ThreadKey)=>isObject(value)&&value.accountId===thread.accountId&&value.chatId===thread.chatId&&value.topicId===thread.topicId;
export function validBotCommands(value:unknown,source:BotCommandSource):value is BotCommandsView{
  const scope=source.kind==="sender"?source.scope:"private",chat=source.kind==="sender"&&source.scope==="conversation"?source.thread.chatId:null;
  if(!isObject(value)||value.accountId!==commandAccount(source)||value.scope!==scope||value.sourceChatId!==chat||!Array.isArray(value.commands)||value.commands.length>128||!bounded(value))return false;
  const seen=new Set<string>();return value.commands.every(row=>{
    if(!isObject(row)||typeof row.command!=="string"||!row.command||!unicode(row.command)||bytes(row.command)>4096||seen.has(row.command)
      ||typeof row.description!=="string"||!unicode(row.description)||bytes(row.description)>4096)return false;
    seen.add(row.command);return true;
  });
}
function boundary(text:string,at:number){return at>=0&&at<=text.length&&!(at>0&&at<text.length&&/[\uD800-\uDBFF]/.test(text[at-1])&&/[\uDC00-\uDFFF]/.test(text[at]));}
export function validMessageReplies(value:unknown,thread:ThreadKey,selection:ReplySelection):value is MessageRepliesView{
  if(!isObject(value)||!sameThread(value.source,thread)||value.sourceMessageId!==selection.messageId||!id(value.threadChatId)||!bounded(value)
    ||!(value.nextCursor===null||discoveryProof(value.nextCursor))
    ||Object.hasOwn(value,"commentContext")&&!commentContext(value.commentContext))return false;
  if(!validPinnedPage({thread:{...thread,chatId:value.threadChatId,topicId:null},items:value.items,nextCursor:value.nextCursor},{...thread,chatId:value.threadChatId,topicId:null}))return false;
  const seen=new Set<string>();return (value.items as ReplyPreview[]).every(item=>{
    if(seen.has(item.messageId)||item.sentAt==="-0"||Object.hasOwn(item,"rowKey")||Object.hasOwn(item,"ownerContext")||("cachedContext" in item&&item.cachedContext!==null&&item.cachedContext!==undefined)
      ||item.text!==null&&!unicode(item.text)||item.text===null&&item.entities.length>0)return false;
    if(!item.entities.every(span=>boundary(item.text??"",span.offset)&&boundary(item.text??"",span.offset+span.length)))return false;
    seen.add(item.messageId);return true;
  });
}
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createWork>>();
export function discoveryWork(client:CoreClient){let work=ledgers.get(client);if(!work){work=createWork();ledgers.set(client,work);}return work;}
type ReadKind="commands"|"replies"|"readers"|"translation"|"transcription"|"botButton";
function createWork(){
  // Account/domain identities are negative admission only, not source authority.
  // They intentionally exclude tokens/scopes so A→B→A or a fresh proof cannot
  // admit a second same-account/domain read while the old actual call is held.
  const pending=new Set<string>(),listeners=new Set<(accountId:string)=>void>();
  const key=(kind:ReadKind,accountId:string)=>JSON.stringify([kind,accountId]),changed=(accountId:string)=>listeners.forEach(listener=>listener(accountId));
  return {subscribe(listener:(accountId:string)=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    busy(kind:ReadKind,accountId:string){return pending.has(key(kind,accountId));},
    async run<T>(kind:ReadKind,accountId:string,current:()=>boolean,read:()=>Promise<T>):Promise<T|null>{
      const identity=key(kind,accountId);if(pending.has(identity)||!current())return null;if(pending.size>=4)throw {code:"conflict"};
      pending.add(identity);changed(accountId);try{const value=await read();return current()?value:null;}finally{pending.delete(identity);changed(accountId);}
    },
  };
}
export function commandRead(client:CoreClient,input:BotCommandSource){
  const source=structuredClone(input),accountId=commandAccount(source),work=discoveryWork(client);let epoch=0,value:BotCommandsView|null=null,notice="";
  return {snapshot:()=>({value,notice,busy:work.busy("commands",accountId)}),
    invalidate(){++epoch;value=null;notice="The command source changed. Read commands again.";},
    hide(){++epoch;value=null;notice="";},
    async read(){if(work.busy("commands",accountId))return;const current=++epoch;value=null;notice="";
      try{const result=await work.run("commands",accountId,()=>current===epoch,()=>client.listBotCommands({source}));if(current!==epoch||result===null)return;
        if(!validBotCommands(result,source))throw {code:"internal"};value=result;
      }catch(cause){if(current===epoch)notice=failureText(cause);}
    },
  };
}
export interface CommentReview { readonly context: string; readonly discussion: string; used: boolean }
export function replyPages(client:CoreClient,inputThread:ThreadKey,inputSelection:ReplySelection){
  const thread=structuredClone(inputThread),selection=structuredClone(inputSelection),work=discoveryWork(client);
  let epoch=0,generation=0,items:ReplyPreview[]=[],cursor:string|null=null,chatId:string|null=null,pages=0,loaded=false,stale=false,notice="";
  let review: CommentReview | null = null;
  const cursors=new Set<string>(),snapshot=()=>({items,generation,loaded,stale,notice,chatId,review,busy:work.busy("replies",thread.accountId),more:cursor!==null,
    capped:cursor!==null&&(pages>=8||items.length>=256),canLoad:loaded&&!stale&&!work.busy("replies",thread.accountId)&&cursor!==null&&pages<8&&items.length<256});
  function currentComment(candidate: CommentReview) {
    return candidate === review && loaded && !stale && !work.busy("replies", thread.accountId);
  }
  return {snapshot,currentComment,
    consumeComment(candidate: CommentReview) {
      if (!currentComment(candidate) || candidate.used) return false;
      candidate.used = true;
      return true;
    },
    appendComment(candidate: CommentReview, item: ReplyPreview) {
      if (!currentComment(candidate) || !candidate.used) return;
      if (!items.some(row => row.messageId === item.messageId)) items = [...items, item];
    },
    invalidate(){++epoch;++generation;items=[];cursor=null;chatId=null;review=null;pages=0;loaded=false;stale=true;cursors.clear();notice="The reply source changed. Refresh replies.";},
    async read(reset:boolean){
      if(work.busy("replies",thread.accountId)||!reset&&!snapshot().canLoad)return;
      const current=++epoch,previous=reset?[]:items,requested=reset?null:cursor,previousChat=reset?null:chatId;notice="";
      if(reset){++generation;items=[];cursor=null;chatId=null;review=null;pages=0;loaded=false;cursors.clear();}stale=false;
      try{const value=await work.run("replies",thread.accountId,()=>current===epoch,()=>client.listMessageReplies({thread,selection,limit:32,cursor:requested}));if(current!==epoch||value===null)return;
        if(!validMessageReplies(value,thread,selection)||previousChat!==null&&value.threadChatId!==previousChat
          ||!reset&&Object.hasOwn(value,"commentContext"))throw {code:"internal"};
        const seen=new Set(previous.map(row=>row.messageId));for(const row of value.items){if(seen.has(row.messageId))throw {code:"conflict"};seen.add(row.messageId);}
        if(value.nextCursor!==null&&(value.nextCursor===requested||cursors.has(value.nextCursor)))throw {code:"conflict"};if(value.nextCursor!==null)cursors.add(value.nextCursor);
        items=[...previous,...value.items];chatId=value.threadChatId;cursor=value.nextCursor;pages=reset?1:pages+1;loaded=true;stale=false;
        if (reset && thread.topicId === null && value.threadChatId !== thread.chatId && commentContext(value.commentContext)) {
          review = { context: value.commentContext, discussion: value.threadChatId, used: false };
        }
      }catch(cause){if(current===epoch){stale=true;notice=failureText(cause);}}
    },
  };
}
export function watchDiscovery(client:CoreClient,accountId:string,invalidate:()=>void,changed:()=>void,available:()=>boolean,initial?:()=>Promise<void>,chatId?:string, channelComments=false){
  let disposed=false,watching=false,failed=false,stop:(()=>void)|undefined;
  const unwatch=discoveryWork(client).subscribe(id=>{if(!disposed&&id===accountId)changed();});
  async function read(work:()=>Promise<void>){if(disposed||!watching||!available())return;const pending=work();changed();await pending;changed();}
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===accountId
      ||change.kind==="topics"&&change.accountId===accountId&&change.chatId===chatId
      || channelComments && (change.kind==="historyClear"&&change.accountId===accountId&&change.chatId===chatId
        || change.kind==="accountVoiceCaptureReset"&&change.accountId===accountId || change.kind==="appLockChanged"))){invalidate();changed();}
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();if(initial)await read(initial);}
  catch{if(!disposed){watching=false;failed=true;invalidate();changed();}}})();
  return {snapshot:()=>({watching,failed}),read,dispose(){disposed=true;watching=false;invalidate();stop?.();unwatch();}};
}
