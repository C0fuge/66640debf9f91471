import type { CoreClient, MemberFilter, MemberPage, MemberPreview, ThreadKey } from "../../core";
import { failureText } from "./shared";
export const memberFilters: MemberFilter[] = ["all","admins","banned","restricted","bots"];
const roles = ["owner","admin","member","restricted","banned","left"];
const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);
const nullableText = (value: unknown) => value === null || typeof value === "string";
const nullableBoolean = (value: unknown) => value === null || typeof value === "boolean";
function decimal(value: unknown, signed: boolean): value is string {
  if (typeof value !== "string" || !(signed ? /^(0|-[1-9]\d{0,18}|[1-9]\d{0,18})$/ : /^(0|[1-9]\d{0,19})$/).test(value)) return false;
  const number = BigInt(value);
  return signed ? number >= -9223372036854775808n && number <= 9223372036854775807n : number <= 18446744073709551615n;
}
export function memberName(member: MemberPreview, fallback = "Name unavailable") {
  return member.displayName || [member.firstName,member.lastName].filter(name=>name!==null&&name.length>0).join(" ") || fallback;
}
export function validMemberPage(value: unknown, thread: ThreadKey, filter: MemberFilter): value is MemberPage {
  if (thread.topicId !== null || !object(value) || !object(value.thread) || value.thread.accountId !== thread.accountId
    || value.thread.chatId !== thread.chatId || value.thread.topicId !== null || value.filter !== filter
    || !Array.isArray(value.items) || value.items.length > 32 || !(value.total === null || decimal(value.total,false))
    || !(value.nextCursor === null || typeof value.nextCursor === "string" && value.nextCursor.length > 0
      && new TextEncoder().encode(value.nextCursor).length <= 4096)) return false;
  return value.items.every(item=>object(item) && typeof item.userId === "string" && item.userId.length > 0
    && !item.userId.startsWith("local:") && new TextEncoder().encode(item.userId).length <= 256
    && typeof item.role === "string" && roles.includes(item.role)
    && [item.displayName,item.firstName,item.lastName,item.username,item.rank].every(nullableText)
    && [item.isBot,item.isContact].every(nullableBoolean) && (item.joinedAt === null || decimal(item.joinedAt,true)));
}
export function memberPages(client: CoreClient, thread: ThreadKey) {
  let filter: MemberFilter = "all", items: MemberPreview[] = [], cursor: string | null = null, total: string | null = null;
  let epoch = 0, pages = 0, busy = false, loaded = false, stale = false, notice = "";
  const cursors = new Set<string>();
  const snapshot = () => ({filter,items,total,busy,loaded,stale,notice,more:cursor!==null,
    capped:cursor!==null&&(pages>=8||items.length>=256),canLoad:loaded&&!busy&&!stale&&cursor!==null&&pages<8&&items.length<256});
  function invalidate(reason="The account or group changed. Refresh members.") {
    ++epoch;items=[];cursor=null;total=null;pages=0;loaded=false;stale=true;notice=reason;cursors.clear();
    // Actual pending RPC admission survives invalidation until the call settles.
  }
  return {
    snapshot,invalidate,
    configure(next: MemberFilter) { if(filter!==next){filter=next;invalidate("Filter changed. Refresh members.");} },
    async read(reset: boolean) {
      if(busy||thread.topicId!==null||!reset&&!snapshot().canLoad)return;
      const original=++epoch,requestedFilter=filter,requested=reset?null:cursor,previous=reset?[]:items;
      if(reset){items=[];cursor=null;total=null;pages=0;loaded=false;cursors.clear();}
      busy=true;notice="";
      try {
        const page=await client.listChatMembers({thread,filter:requestedFilter,limit:32,cursor:requested});
        if(original!==epoch)return;
        if(!validMemberPage(page,thread,requestedFilter))throw {code:"internal"};
        const ids=new Set(previous.map(item=>item.userId));
        for(const item of page.items){if(ids.has(item.userId))throw {code:"conflict"};ids.add(item.userId);}
        if(page.nextCursor!==null&&(page.nextCursor===requested||cursors.has(page.nextCursor)))throw {code:"conflict"};
        if(page.nextCursor!==null)cursors.add(page.nextCursor);
        items=[...previous,...page.items];cursor=page.nextCursor;total=page.total;pages=reset?1:pages+1;loaded=true;stale=false;
      } catch(cause) {if(original===epoch){stale=true;notice=failureText(cause)+" Refresh members before loading more.";}}
      finally {busy=false;}
    },
  };
}
export function watchMembers(client: CoreClient, thread: ThreadKey, session: ReturnType<typeof memberPages>,
  changed:()=>void, available:()=>boolean) {
  let ownNotice=0,disposed=false,watching=false,failed=false,unsubscribe:(()=>void)|undefined;
  async function read(reset:boolean){
    if(disposed||!watching||!available()||session.snapshot().busy)return;
    ownNotice=1;const pending=session.read(reset);changed();try{await pending;}finally{ownNotice=0;if(!disposed)changed();}
  }
  void(async()=>{
    try {
      const stop=await client.subscribe(change=>{
        const exact=change.kind==="chatInvalidated"&&change.accountId===thread.accountId&&change.chatId===thread.chatId;
        if(!disposed&&exact&&session.snapshot().busy&&ownNotice>0){--ownNotice;return;}
        if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="account"&&change.accountId===thread.accountId||exact)){
          session.invalidate();changed();
        }
      });
      if(disposed){stop();return;}unsubscribe=stop;watching=true;changed();await read(true);
    } catch {if(!disposed){watching=false;failed=true;session.invalidate();changed();}}
  })();
  return {snapshot:()=>({watching,failed}),read,dispose(){disposed=true;watching=false;session.invalidate();unsubscribe?.();}};
}
