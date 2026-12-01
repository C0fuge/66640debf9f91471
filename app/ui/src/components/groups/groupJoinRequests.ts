import type { AccountSummary,ChatSummary,CoreClient,GroupJoinRequestView,GroupJoinRequestsPage,PluginSummary,ThreadKey } from "../../core";
import { selectableJoinRequest,validGroupJoinRequest,validGroupJoinRequestsPage } from "../../core/groupJoinRequests";
import { inviteHumanLabel,invitePeerId } from "../../core/groupMemberInvite";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";
export function groupJoinRequestsAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
 const thread=row.thread,api=plugin?.negotiatedApi;
 const live=thread.topicId===null&&invitePeerId(thread.accountId)&&invitePeerId(thread.chatId)&&["group","supergroup"].includes(row.kind)&&thread.accountId===account?.accountId&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
 const read=!!live&&!!api&&Number.isSafeInteger(api.major)&&Number.isSafeInteger(api.minor)&&api.major===1&&api.minor>=7&&["join_requests","join_requests.preview"].every(key=>plugin?.capabilities?.[key]===true)&&typeof client.readGroupJoinRequests==="function"&&typeof client.checkGroupJoinRequest==="function"&&typeof client.answerGroupJoinRequest==="function";
 return {read,set:read&&inviteHumanLabel(account?.label),accountLabel:inviteHumanLabel(account?.label)?account!.label!:"Selected account",scope:JSON.stringify([account,plugin?.pluginId,plugin?.phase,plugin?.negotiatedApi,plugin?.capabilities])};
}
export type JoinRequestsAccess=ReturnType<typeof groupJoinRequestsAccess>;
export type JoinRequestAction=Readonly<{thread:ThreadKey;context:string;userId:string;targetTitle:string;userLabel:string;accountLabel:string;requestedAt:string;about:string|null;operation:"approve"|"decline";revision:number;scope:string;newIntent:boolean}>;
type JoinReceipt=Extract<GroupActionReceipt,{field:"joinRequest"}>;
let revisionSerial=0;
export function groupJoinRequestsSession(client:CoreClient,originalThread:ThreadKey,access:()=>JoinRequestsAccess){
 const thread=Object.freeze({...originalThread}),key=threadId(thread),ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
 let page:GroupJoinRequestsPage|null=null,view:GroupJoinRequestView|null=null,selected:string|null=null,reading=false,notice="",mounted=false,epoch=0,lifecycle=0,pageDeadline=0,pairDeadline=0,reviewedOperation:"approve"|"decline"|null=null,admitting:"list"|"check"|"answer"|null=null,timer:ReturnType<typeof setTimeout>|undefined;
 const methods={list:client.readGroupJoinRequests,check:client.checkGroupJoinRequest,answer:client.answerGroupJoinRequest};
 const sameMethods=()=>client.readGroupJoinRequests===methods.list&&client.checkGroupJoinRequest===methods.check&&client.answerGroupJoinRequest===methods.answer;
 let stopView=()=>{},stopWork=()=>{};
 const changed=()=>listeners.forEach(listener=>listener());
 const receipts=()=>ledger.receipts.filter((receipt):receipt is JoinReceipt=>receipt.field==="joinRequest"&&threadId(receipt.thread)===key);
 const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
 const unknown=()=>receipts().some(receipt=>receipt.phase==="unknown");
 function revokePair(){epoch=++revisionSerial;view=null;reviewedOperation=null;pairDeadline=0;clearTimeout(timer);}
 function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;revokePair();page=null;selected=null;pageDeadline=0;changed();}
 function expire(){if(pairDeadline&&Date.now()>=pairDeadline||!view&&pageDeadline&&Date.now()>=pageDeadline)invalidate();}
 function schedule(deadline:number){clearTimeout(timer);timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));}
 const canRead=()=>{expire();return mounted&&sameMethods()&&access().read&&!reading&&!busy();};
 const canCheck=()=>canRead()&&!!page?.selectionContext&&Date.now()<pageDeadline&&selected!==null&&page.requests.some(row=>row.userId===selected&&selectableJoinRequest(row));
 const canReview=()=>{expire();return mounted&&sameMethods()&&access().read&&access().set&&!busy()&&!reading&&!ledger.capacityBlocked()&&Date.now()<pairDeadline&&!!view?.canApprove&&view.canDecline&&!!view.context&&view.userId===selected;};
 const canSubmit=(action:JoinRequestAction)=>!!action&&!!view&&canReview()&&["approve","decline"].includes(action.operation)&&action.operation===reviewedOperation&&action.revision===epoch&&action.context===view.context&&action.userId===view.userId&&action.targetTitle===view.title&&action.userLabel===view.userLabel&&action.requestedAt===view.requestedAt&&action.about===view.about&&action.accountLabel===access().accountLabel&&action.scope===access().scope&&threadId(action.thread)===key&&(!unknown()||action.newIntent===true);
 function ownInvalidation(){if(admitting===null){invalidate();return;}revokePair();if(admitting==="list"){page=null;selected=null;pageDeadline=0;}else if(page){page=Object.freeze({...page,nextCursor:null,selectionContext:null});pageDeadline=0;}changed();}
 return {activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();stopView=work.watchView(accountId=>{if(accountId===thread.accountId)ownInvalidation();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
 subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
 snapshot(){expire();return {page,view,selected,draft:ledger.drafts.get(key)?.joinRequest??null,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked()};},invalidate,canRead,canCheck,canReview,canSubmit,unknown,
 choose(userId:string){if(!canRead()||!page?.selectionContext||Date.now()>=pageDeadline)return;const row=page.requests.find(row=>row.userId===userId&&selectableJoinRequest(row));if(!row)return;selected=userId;revokePair();schedule(pageDeadline);const saved=ledger.drafts.get(key)?.joinRequest;ledger.drafts.set(key,{...ledger.drafts.get(key),joinRequest:Object.freeze({userId,label:row.userLabel!,operation:saved?.userId===userId?saved.operation:null})});ledger.notify();changed();},
 review(operation:JoinRequestAction["operation"]):JoinRequestAction|null {if(!canReview()||!view?.context||view.title===null||view.userLabel===null||view.requestedAt===null||!["approve","decline"].includes(operation))return null;
 reviewedOperation=operation;epoch=++revisionSerial;const saved=ledger.drafts.get(key)?.joinRequest;if(saved&&saved.operation!==operation){ledger.drafts.set(key,{...ledger.drafts.get(key),joinRequest:Object.freeze({...saved,operation})});}
 return Object.freeze({thread,context:view.context,userId:view.userId,targetTitle:view.title,userLabel:view.userLabel,accountLabel:access().accountLabel,requestedAt:view.requestedAt,about:view.about,operation,revision:epoch,scope:access().scope,newIntent:false});},
 async read(next=false){if(!canRead()||next&&(!page?.nextCursor||Date.now()>=pageDeadline))return;const cursor=next?page!.nextCursor:null,chain=next?pageDeadline:0,identity=lifecycle,scope=access().scope;reading=true;notice="";let original=epoch,deadline=0;changed();
 try{admitting="list";const request=work.run(thread.accountId,()=>{original=epoch;deadline=chain||Date.now()+60_000;return methods.list.call(client,{thread,limit:32,cursor});});admitting=null;const response=await request;
 if(!mounted||identity!==lifecycle||original!==epoch||!sameMethods()||!access().read||scope!==access().scope||Date.now()>=deadline)return;
 if(!validGroupJoinRequestsPage(response,thread))throw {code:"internal"};page=structuredClone(response);page.requests.forEach(Object.freeze);Object.freeze(page.requests);Object.freeze(page.thread);Object.freeze(page);pageDeadline=deadline;schedule(deadline);
 }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{admitting=null;reading=false;changed();}},
 async check(){if(!canCheck()||!selected||!page?.selectionContext)return;const userId=selected,selectionContext=page.selectionContext,identity=lifecycle,scope=access().scope;reading=true;notice="";let original=epoch,deadline=0;changed();
 try{admitting="check";const request=work.run(thread.accountId,()=>{original=epoch;deadline=Date.now()+60_000;return methods.check.call(client,{thread,userId,selectionContext});});admitting=null;const response=await request;
 if(!mounted||identity!==lifecycle||original!==epoch||!sameMethods()||!access().read||scope!==access().scope||Date.now()>=deadline)return;
 if(!validGroupJoinRequest(response,thread,userId))throw {code:"internal"};view=structuredClone(response);Object.freeze(view.thread);Object.freeze(view);pairDeadline=deadline;schedule(deadline);
 }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{admitting=null;reading=false;changed();}},
 async perform(action:JoinRequestAction){if(!canSubmit(action))return;const {context,userId,targetTitle,userLabel,accountLabel,operation}=action,identity=lifecycle,scope=access().scope,deadline=pairDeadline;
 const receipt=ledger.admit({thread,field:"joinRequest",operation,accountLabel,userLabel,targetLabel:targetTitle,meaning:operation==="approve"?"admitToGroup":"dismissRequest",phase:"pending",notice:""});if(!receipt)return;ledger.notify();let original=epoch;
 const current=()=>Date.now()<deadline&&sameMethods()&&mounted&&identity===lifecycle&&original===epoch&&access().read&&access().set&&scope===access().scope;
 try{admitting="answer";const request=work.run(thread.accountId,()=>{original=epoch;return methods.answer.call(client,{thread,userId,context,approve:operation==="approve"});});admitting=null;const result=await request;if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};receipt.phase="acknowledged";receipt.notice=operation==="approve"?"Telegram acknowledged approval; this person was observed as a group member.":"Telegram acknowledged decline; the request is no longer pending and this person is not a member.";
 }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";receipt.notice=receipt.phase==="unknown"?"The request answer may have completed. This earlier outcome remains unknown; another answer requires a separate explicit review.":failureText(cause);}finally{admitting=null;ledger.notify();changed();}},
 dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
 };
}
