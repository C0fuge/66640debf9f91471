import type { ChatSummary,CoreClient,ThreadKey,TopicPage,TopicSource,TopicSummary } from "../../core";
import { failureText,threadId } from "./shared";
const object=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);
const text=(value:unknown)=>value===null||typeof value==="string";
const id=(value:unknown):value is string=>typeof value==="string"&&value.length>0&&!value.startsWith("local:")&&new TextEncoder().encode(value).length<=256;
function decimal(value:unknown,signed:boolean):value is string{
  return typeof value==="string"&&/^(0|[1-9]\d{0,18}|-[1-9]\d{0,18})$/.test(value)
    &&BigInt(value)>=(signed?-9223372036854775808n:0n)&&BigInt(value)<=9223372036854775807n;
}
export function validTopic(value:unknown,parent:ThreadKey,topicId?:string):value is TopicSummary{
  return object(value)&&object(value.thread)&&value.thread.accountId===parent.accountId&&value.thread.chatId===parent.chatId
    &&id(value.thread.topicId)&&(topicId===undefined||value.thread.topicId===topicId)&&typeof value.title==="string"
    &&text(value.iconEmoji)&&(value.iconCustomEmojiId===null||id(value.iconCustomEmojiId))
    &&(value.iconColor===null||typeof value.iconColor==="number"&&Number.isInteger(value.iconColor)&&value.iconColor>=0&&value.iconColor<=0xffffff)
    &&[value.isGeneral,value.pinned,value.closed,value.hidden].every(flag=>typeof flag==="boolean")
    &&[value.unreadCount,value.unreadMentions,value.unreadReactions].every(count=>decimal(count,false))
    &&(value.lastMessageAt===null||decimal(value.lastMessageAt,true))&&text(value.lastMessagePreview);
}
function safeCount(value: string) {
  const count = BigInt(value);
  const ceiling = BigInt(Number.MAX_SAFE_INTEGER);
  return Number(count > ceiling ? ceiling : count);
}

export function topicChat(parent:ChatSummary,topic:TopicSummary,checked:boolean):ChatSummary{
  return {...parent,thread:topic.thread,title:topic.title,pinned:topic.pinned,
    canPost:!checked||parent.canPost===false||topic.closed?false:parent.canPost,
    unreadCount:safeCount(topic.unreadCount),unreadMentions:safeCount(topic.unreadMentions),unreadReactions:safeCount(topic.unreadReactions),
    markedUnread:null,lastMessageAt:topic.lastMessageAt,lastMessagePreview:topic.lastMessagePreview,lastMessageKind:null};
}
export function topicPages(client:CoreClient,thread:ThreadKey){
  let source:TopicSource="cache",items:TopicSummary[]=[],cursor:string|null=null,pages=0,epoch=0,actionContext:string|null=null;
  const proofs=new Map<string,string>();
  let busy=false,loaded=false,stale=false,notice="";const cursors=new Set<string>();
  const snapshot=()=>({source,items,busy,loaded,stale,notice,generation:epoch,actionContext,more:cursor!==null,capped:cursor!==null&&(pages>=8||items.length>=256),
    canLoad:loaded&&!busy&&!stale&&cursor!==null&&pages<8&&items.length<256});
  function invalidate(reason="The account or forum changed. Reload topics."){
    ++epoch;items=[];cursor=null;pages=0;loaded=false;stale=true;notice=reason;cursors.clear();proofs.clear();actionContext=null;
  }
  function staleActions(reason="Topics changed. Reload remote topics before another action."){
    proofs.clear();actionContext=null;cursor=null;stale=true;notice=reason;
  }
  return {snapshot,invalidate,staleActions,
    proofFor(topicId?:string){return source==="remote"&&loaded&&!busy&&!stale?(topicId===undefined?actionContext:proofs.get(topicId)??null):null;},
    consumeProof(token:string){if(!token||source!=="remote"||busy||stale||!(actionContext===token||[...proofs.values()].includes(token)))return false;
      staleActions("Topic action submitted. Reload remote topics before another action.");return true;},
    configure(next:TopicSource){if(next!==source){source=next;invalidate("Topic source changed. Reload topics.");}},
    async read(reset:boolean){
      if(busy||thread.topicId!==null||!reset&&!snapshot().canLoad)return;
      const original=++epoch,requestedSource=source,requested=reset?null:cursor,previous=reset?[]:items;
      if(reset){items=[];cursor=null;pages=0;loaded=false;cursors.clear();proofs.clear();actionContext=null;}busy=true;notice="";
      try{
        const page=await client.listChatTopics({thread,source:requestedSource,limit:32,cursor:requested});
        if(original!==epoch)return;
        if(!object(page)||!object(page.thread)||(page.thread.accountId!==thread.accountId||page.thread.chatId!==thread.chatId||page.thread.topicId!==null)||page.source!==requestedSource
          ||!Array.isArray(page.items)||page.items.length>32||!page.items.every(item=>validTopic(item,thread))
          ||!(page.nextCursor===null||typeof page.nextCursor==="string"&&page.nextCursor.length>0&&new TextEncoder().encode(page.nextCursor).length<=4096)
          ||!(page.actionContext===undefined||page.actionContext===null||requestedSource==="remote"&&typeof page.actionContext==="string"&&page.actionContext.length>0&&new TextEncoder().encode(page.actionContext).length<=4096))throw {code:"internal"};
        const ids=new Set(previous.map(item=>item.thread.topicId));for(const item of page.items){if(ids.has(item.thread.topicId))throw {code:"conflict"};ids.add(item.thread.topicId);}
        if(page.nextCursor!==null&&(page.nextCursor===requested||cursors.has(page.nextCursor)))throw {code:"conflict"};
        if(page.nextCursor!==null)cursors.add(page.nextCursor);
        items=[...previous,...page.items];cursor=page.nextCursor;pages=reset?1:pages+1;loaded=true;stale=false;
        actionContext=page.actionContext??null;
        if(actionContext)for(const item of page.items)proofs.set(item.thread.topicId!,actionContext);
      }catch(cause){if(original===epoch){stale=true;notice=failureText(cause)+" Reload topics before loading more.";}}finally{busy=false;}
    }};
}
export function watchTopics(client:CoreClient,thread:ThreadKey,session:ReturnType<typeof topicPages>,changed:()=>void,available:(source:TopicSource)=>boolean){
  let disposed=false,watching=false,failed=false,cacheDirty=false,unsubscribe:(()=>void)|undefined;
  async function read(reset:boolean){
    if(disposed||!watching||!available(session.snapshot().source)||session.snapshot().busy)return;
    cacheDirty=false;const pending=session.read(reset);changed();await pending;if(disposed)return;changed();
    if(cacheDirty&&session.snapshot().source==="cache")await read(true);
  }
  void(async()=>{try{const stop=await client.subscribe(change=>{
    if(disposed)return;
    if(change.kind==="topics"&&change.accountId===thread.accountId&&change.chatId===thread.chatId){
      if(session.snapshot().source==="cache"){cacheDirty=true;session.invalidate("Cached topics changed. Reloading…");changed();if(!session.snapshot().busy)void read(true);}
      // A pending remote page materializes itself before replying. A mutation's
      // own acknowledged cache event stales proof/order, not its UI generation.
      else if(!session.snapshot().busy){session.staleActions();changed();}
    }else if(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===thread.accountId){session.invalidate();changed();}
  });if(disposed){stop();return;}unsubscribe=stop;watching=true;changed();await read(true);
  }catch{if(!disposed){watching=false;failed=true;session.invalidate();changed();}}})();
  return {snapshot:()=>({watching,failed}),read,dispose(){disposed=true;watching=false;session.invalidate();unsubscribe?.();}};
}
// Addressed cache validation serializes actual reads and drops any generation
// superseded by an account/reset event, even before the next read can start.
export function watchSelectedTopic(client:CoreClient,thread:ThreadKey,accept:(topic:TopicSummary)=>void,failed:(cause:unknown)=>void,invalidated:()=>void){
  let disposed=false,listening=false,running=false,dirty=true,epoch=0,unsubscribe:(()=>void)|undefined;
  function drain(){
    if(disposed||!listening||running||!dirty)return;dirty=false;running=true;const original=epoch;
    void(async()=>{try{const value=await client.getChatTopic({thread});if(disposed||original!==epoch)return;
      if(!validTopic(value,thread,thread.topicId??""))throw {code:"internal"};accept(value);
    }catch(cause){if(!disposed&&original===epoch)failed(cause);}finally{running=false;drain();}})();
  }
  invalidated();
  void(async()=>{try{const stop=await client.subscribe(change=>{if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||(change.kind==="account"&&change.accountId===thread.accountId||change.kind==="topics"&&change.accountId===thread.accountId&&change.chatId===thread.chatId))){
    ++epoch;dirty=true;invalidated();drain();}});if(disposed){stop();return;}unsubscribe=stop;listening=true;drain();
  }catch(cause){if(!disposed)failed(cause);}})();
  return ()=>{disposed=true;++epoch;unsubscribe?.();};
}
