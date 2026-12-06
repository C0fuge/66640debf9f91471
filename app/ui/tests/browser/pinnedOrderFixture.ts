import type { CoreChange,CoreRequest,PinnedOrderKind,PinnedOrderReceipt,PinnedOrderView,PluginSummary } from "../../src/core";
export function pinnedOrderFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
 let serial=0,enabled=false,next:"normal"|"pending"|"unknown"|"lost"|"holdRead"|"lateNotice"="normal",release:(()=>void)|undefined;
 let originalApi=plugin.negotiatedApi;let originalCaps={...plugin.capabilities};
 const calls:CoreRequest[]=[],tokens=new Map<string,PinnedOrderView>(),receipts=new Map<string,PinnedOrderReceipt>(),late:string[]=[];
 const token=()=> (++serial+0x900000).toString(16).padStart(32,"0");
 const publish=(accountId:string)=>listeners.forEach(f=>f({kind:"pinnedOrderInvalidated",accountId}));
 return {calls:()=>structuredClone(calls),next(mode:typeof next){next=mode;},release(){release?.();release=undefined;},late(){late.splice(0).forEach(publish);},
  invalidate(accountId:string){for(const [key,value]of tokens)if(value.accountId===accountId)tokens.delete(key);publish(accountId);},
  enable(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originalCaps={...plugin.capabilities};}enabled=value;tokens.clear();if(value){plugin.negotiatedApi={major:1,minor:14};plugin.capabilities={...plugin.capabilities,"chat.reorder_pinned.preview":true,"chat.reorder_pinned":{review_profile:1,folder:"inbox",force:false}};}else{plugin.negotiatedApi=originalApi;plugin.capabilities={...originalCaps};}listeners.forEach(f=>f({kind:"inventory"}));},
  async read(params:{accountId:string}):Promise<PinnedOrderView>{calls.push({method:"reviewPinnedOrder",params:{...params}});if(!enabled)throw Error();const mode=next;next="normal";
   const context=token(),value:PinnedOrderView={accountId:params.accountId,accountLabel:"Original <account> & длинное имя 😀 ".repeat(4),folder:"inbox",context,canReorder:true,items:(["user","bot","savedMessages","basicGroup","supergroup","broadcast"] satisfies PinnedOrderKind[]).map((kind,index)=>({itemId:token(),label:`${index+1} Literal <${kind}> & Длинное имя 😀 `.repeat(3),kind}))};
   tokens.set(context,value);if(mode==="lateNotice")late.push(params.accountId);else publish(params.accountId);if(mode==="holdRead")await new Promise<void>(resolve=>{release=resolve;});return structuredClone(value);},
  async discard(params:{accountId:string;context:string}):Promise<null>{calls.push({method:"discardPinnedOrder",params:{...params}});if(tokens.get(params.context)?.accountId===params.accountId)tokens.delete(params.context);return null;},
  async apply(params:{accountId:string;context:string;itemIds:string[]}):Promise<PinnedOrderReceipt>{calls.push({method:"reorderPinnedChats",params:structuredClone(params)});const source=tokens.get(params.context);tokens.delete(params.context);if(!source||source.accountId!==params.accountId||params.itemIds.length!==source.items.length||new Set(params.itemIds).size!==source.items.length||params.itemIds.some(id=>!source.items.some(item=>item.itemId===id))||params.itemIds.every((id,index)=>id===source.items[index].itemId))throw Error();
   const mode=next;next="normal";const value:PinnedOrderReceipt={accountId:params.accountId,attempt:token(),status:mode==="pending"?"pending":mode==="unknown"?"unknown":"acknowledged"};receipts.set(value.attempt,value);publish(params.accountId);if(mode==="lost")throw Error();return {...value};},
  async status(params:{attempt:string}):Promise<PinnedOrderReceipt>{calls.push({method:"pinnedOrderStatus",params:{...params}});const value=receipts.get(params.attempt);if(!value)throw Error();return {...value};},
 };
}
