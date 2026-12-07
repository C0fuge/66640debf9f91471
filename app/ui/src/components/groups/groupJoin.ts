import type { AccountSummary,CoreClient,GroupJoinReview,PluginSummary,ThreadKey } from "../../core";
import { closed,creationAccount,creationLabel } from "../../core/groupCreate";
import { joinLink,maxJoinLink,validGroupJoinReview,validJoinedGroup,validJoinApproval,isGroupJoinRefusal,JOIN_UNKNOWN,JOIN_REFUSED } from "../../core/groupJoin";
import { chatSettingsWork } from "../chatSettingsWork";
import { groupActionLedger,type GroupJoiningReceipt } from "./groupActionLedger";
import type { PrepareCreationNavigation } from "./groupCreate";
export type PrepareJoinNavigation=PrepareCreationNavigation;
export function groupJoinAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined){
 const api=plugin?.negotiatedApi;
 const max=plugin?.pluginId==="max",joinCap=plugin?.capabilities?.["group.join_by_link"];
 const live=!!account&&creationAccount(account.accountId)&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
 const supported=live&&!!api&&Number.isSafeInteger(api.major)&&Number.isSafeInteger(api.minor)&&api.major===1&&api.minor>=(max?17:10)&&["chat.get","group.join_by_link.preview"].every(key=>plugin?.capabilities?.[key]===true)&&(max?closed(joinCap,["review_profile"])&&joinCap.review_profile===2:joinCap===true)&&[client.reviewGroupJoin,client.joinGroupByLink,client.openJoinedGroup,client.listChats].every(method=>typeof method==="function");
 return {max,read:!!supported&&creationLabel(account?.label),accountLabel:creationLabel(account?.label)?account!.label!:"Selected account",scope:JSON.stringify([account,plugin?.pluginId,plugin?.phase,api,plugin?.capabilities])};
}
export type JoinAccess=ReturnType<typeof groupJoinAccess>;
export type JoinAction=Readonly<{accountId:string;accountLabel:string;link:string;context:string;title:string;about:string;kind:NonNullable<GroupJoinReview["kind"]>;revision:number;scope:string;newIntent:boolean}>;
const openings=new WeakMap<GroupJoiningReceipt,Readonly<{thread:ThreadKey;openContext:string;scope:string}>>();
const ACK="Telegram acknowledged joining; a fresh check confirmed membership.";
const OPEN_FAILED="Joining is acknowledged. This saved group cannot be opened in the current connection.";
let revision=0;
export function groupJoinSession(client:CoreClient,accountId:string,access:()=>JoinAccess){
 const ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
 const methods={review:client.reviewGroupJoin,join:client.joinGroupByLink,open:client.openJoinedGroup,list:client.listChats};
 const same=()=>client.reviewGroupJoin===methods.review&&client.joinGroupByLink===methods.join&&client.openJoinedGroup===methods.open&&client.listChats===methods.list;
 // Secret-bearing state belongs only to this mounted session. Never add it to
 // the client ledger, drafts, receipts, diagnostics or browser storage.
 let mounted=false,epoch=++revision,lifecycle=0,reading=false,ownWork=false,link="",notice="",view:Readonly<GroupJoinReview>|null=null,deadline=0,scope="",timer:ReturnType<typeof setTimeout>|undefined;
 let stopView=()=>{},stopWork=()=>{};
 const changed=()=>listeners.forEach(listener=>listener());
 const receipts=()=>ledger.joiningReceipts.filter(row=>row.accountId===accountId);
 const busy=()=>work.busy(accountId)||receipts().some(row=>row.phase==="pending");
 const unknown=()=>receipts().some(row=>row.phase==="unknown");
 const losePending=()=>{for(const row of receipts())if(row.phase==="pending"){row.phase="unknown";row.notice=JOIN_UNKNOWN;}ledger.notify();};
 function invalidate(identity=false){if(identity){++lifecycle;losePending();}epoch=++revision;link="";view=null;clearTimeout(timer);changed();}
 const fresh=()=>mounted&&same()&&access().read&&scope===access().scope&&Date.now()<deadline;
 const canReview=()=>mounted&&same()&&access().read&&!reading&&!busy()&&!ledger.capacityBlocked()&&(access().max?maxJoinLink(link):joinLink(link));
 const matches=(a:JoinAction)=>fresh()&&!reading&&!busy()&&!ledger.capacityBlocked()&&view?.state==="eligible"&&view.canJoin&&view.context===a.context&&a.accountId===accountId&&a.accountLabel===access().accountLabel&&a.link===link&&a.title===view.title&&a.about===view.about&&a.kind===view.kind&&a.revision===epoch&&a.scope===scope;
 async function run<T>(call:()=>Promise<T>,owner?:object){ownWork=true;try{return await work.run(accountId,call,owner);}finally{ownWork=false;}}
 return {
  activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();stopView=work.watchView(id=>{if(id===accountId&&!ownWork)invalidate();});stopWork=work.subscribe(id=>{if(id===accountId)changed();});ledger.listeners.add(changed);},
  subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
  snapshot:()=>({link,view:fresh()?view:null,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked()}),
  invalidate,canReview,unknown,reviewMatches:matches,canSubmit:(a:JoinAction)=>matches(a)&&(!unknown()||a.newIntent===true),
  setLink(value:string){invalidate();link=value;notice="";changed();},
  cancelReview(){invalidate();},
  async review():Promise<JoinAction|null>{if(!canReview())return null;
   const input=Object.freeze({accountId,link}),identity=lifecycle,originalScope=access().scope,originalLabel=access().accountLabel,admitted=Date.now();invalidate();const original=epoch;reading=true;notice="";changed();
   try{const response=await run(()=>methods.review.call(client,input));
    if(!mounted||identity!==lifecycle||original!==epoch||!same()||!access().read||originalScope!==access().scope||originalLabel!==access().accountLabel||Date.now()>=admitted+60_000)return null;
    if(!validGroupJoinReview(response,accountId,access().max))throw Error();
    view=Object.freeze({...response});link=input.link;scope=originalScope;deadline=admitted+60_000;epoch=++revision;timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));
    if(view.state!=="eligible"||!view.canJoin||!view.context||view.title===null||view.about===null||view.kind===null){notice=view.state==="alreadyMember"?"You are already a member. No join was sent.":"This invitation cannot be used here.";link="";return null;}
    return Object.freeze({accountId,accountLabel:originalLabel,link,context:view.context,title:view.title,about:view.about,kind:view.kind,revision:epoch,scope,newIntent:false});
   }catch{if(mounted&&identity===lifecycle){invalidate();notice="Could not review this invitation. Enter the link and review again.";}return null;}finally{reading=false;changed();}
  },
  async perform(action:JoinAction):Promise<GroupJoiningReceipt|null>{if(!matches(action)||unknown()&&!action.newIntent)return null;
   const identity=lifecycle,originalScope=scope,finalDeadline=Math.min(deadline,Date.now()+60_000),input=Object.freeze({accountId,context:action.context});
   const receipt=ledger.admitJoining({accountId,accountLabel:action.accountLabel,targetLabel:action.title,phase:"pending",notice:""});if(!receipt)return null;
   invalidate();const original=epoch;ledger.notify();
   const current=()=>receipt.phase==="pending"&&mounted&&identity===lifecycle&&same()&&access().read&&originalScope===access().scope&&original===epoch&&Date.now()<finalDeadline;
   const attemptTimer=setTimeout(()=>{if(receipt.phase==="pending"){receipt.phase="unknown";receipt.notice=JOIN_UNKNOWN;ledger.notify();}},Math.max(0,finalDeadline-Date.now()));
   try{const result=await run(()=>{if(!current())throw Error();return methods.join.call(client,input);});
    if(!current())throw Error();
    if(access().max&&validJoinApproval(result)){
     receipt.phase="approvalRequested";receipt.notice="MAX confirmed that the request is awaiting approval.";
    }else{
     if(!validJoinedGroup(result,accountId,false,access().max))throw Error();
     receipt.phase="acknowledged";receipt.notice=access().max?"MAX confirmed membership in this chat.":ACK;openings.set(receipt,Object.freeze({thread:Object.freeze({...result.thread}),openContext:result.openContext,scope:originalScope}));
    }
   }catch(cause){receipt.phase=current()&&isGroupJoinRefusal(cause)?"refused":"unknown";receipt.notice=receipt.phase==="refused"?JOIN_REFUSED:JOIN_UNKNOWN;}
   finally{clearTimeout(attemptTimer);ledger.notify();changed();}
   return receipt;
  },
  async open(receipt:GroupJoiningReceipt,prepare:PrepareJoinNavigation):Promise<ThreadKey|null>{const opening=openings.get(receipt);if(!mounted||!same()||!access().read||receipt.phase!=="acknowledged"||!receipts().includes(receipt)||!opening||opening.scope!==access().scope||busy())return null;
   const identity=lifecycle,originalScope=access().scope,owner={};notice="";
   const current=()=>mounted&&identity===lifecycle&&same()&&access().read&&originalScope===access().scope&&receipt.phase==="acknowledged"&&receipts().includes(receipt)&&openings.get(receipt)===opening&&!work.busyExcept(accountId,owner);
   try{return await run(async()=>{
    const navigate=await prepare(opening.thread);if(!current())throw Error();
    const result=await methods.open.call(client,{accountId,openContext:opening.openContext});
    if(!current()||!validJoinedGroup(result,accountId,true,access().max)||result.thread.chatId!==opening.thread.chatId)throw Error();
    // Synchronous captured-row selection immediately follows the pure row check.
    navigate();return Object.freeze({...result.thread});
   },owner);}catch{notice=OPEN_FAILED;changed();return null;}
  },
  openNavigationFailed(){notice=OPEN_FAILED;changed();},
  dispose(){mounted=false;++lifecycle;losePending();invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
 };
}
