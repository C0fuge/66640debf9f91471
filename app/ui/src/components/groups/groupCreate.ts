import type { AccountSummary,ChatSummary,CoreClient,GroupCreateChoices,GroupCreateReview,PluginSummary,ThreadKey } from "../../core";
import { closed,creationAccount,creationTitle,creationLabel,validGroupCreateChoices,validGroupCreateReview,validCreatedGroup,isGroupCreateRefusal } from "../../core/groupCreate";
import { chatSettingsWork } from "../chatSettingsWork";
import { groupActionLedger,type GroupCreationReceipt } from "./groupActionLedger";

export function groupCreateAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined){
 const api=plugin?.negotiatedApi;
 const live=!!account&&creationAccount(account.accountId)&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
 const capabilities=plugin?.capabilities;
 const create=capabilities?.["group.create"];
 const profile=plugin?.pluginId==="max"
  ? !!api&&api.minor>=18&&closed(create,["kinds","review_profile"])&&create.review_profile===2
    &&Array.isArray(create.kinds)&&create.kinds.length===1&&create.kinds[0]==="group"
  : !!api&&api.minor>=9&&capabilities?.["contacts.list"]===true&&create===true;
 const supported=live&&!!api&&Number.isSafeInteger(api.major)&&Number.isSafeInteger(api.minor)&&api.major===1
  &&profile&&capabilities?.["chat.get"]===true&&capabilities?.["group.create.preview"]===true
  &&[client.readGroupCreateChoices,client.reviewGroupCreate,client.createGroup,client.openCreatedGroup].every(method=>typeof method==="function");
 return {read:!!supported&&creationLabel(account?.label),accountLabel:creationLabel(account?.label)?account!.label!:"Selected account",scope:JSON.stringify([account,plugin?.pluginId,plugin?.phase,api,plugin?.capabilities])};
}
// Preparation may await ordinary cached rows. Its returned navigation is
// synchronous and runs only after the final original-row Open check.
export type PrepareCreationNavigation=(thread:Readonly<ThreadKey>)=>Promise<()=>void>;
export async function prepareCreatedGroupNavigation(client:CoreClient,thread:Readonly<ThreadKey>,current:()=>boolean,select:(row:ChatSummary)=>void):Promise<()=>void>{
 const list=client.listChats,target=Object.freeze({...thread});
 const valid=()=>current()&&client.listChats===list;
 if(!valid())throw Error();
 const rows=await list.call(client,{accountId:target.accountId,archived:null});
 if(!valid())throw Error();
 const row=rows.find(value=>value.thread.accountId===target.accountId&&value.thread.chatId===target.chatId&&value.thread.topicId===target.topicId);
 if(!row)throw Error();
 const observed=Object.freeze(structuredClone(row));Object.freeze(observed.thread);
 return ()=>{if(!valid())throw Error();select(observed);};
}
export type CreationAccess=ReturnType<typeof groupCreateAccess>;
export type CreationAction=Readonly<{accountId:string;accountLabel:string;title:string;userId:string;userLabel:string;autoDeleteSeconds:number;kind:"basicGroup";context:string;revision:number;scope:string;newIntent:boolean}>;
const openings=new WeakMap<GroupCreationReceipt,Readonly<{thread:ThreadKey;openContext:string;scope:string}>>();
const UNKNOWN="A group may have been created and the person may be missing. This outcome remains unknown. This action is not retried.";
const ACK="The group was created. A fresh check confirmed both members.";
let revision=0;
export function groupCreateSession(client:CoreClient,accountId:string,access:()=>CreationAccess){
 const ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
 const methods={choices:client.readGroupCreateChoices,review:client.reviewGroupCreate,create:client.createGroup,open:client.openCreatedGroup,list:client.listChats};
 const same=()=>client.readGroupCreateChoices===methods.choices&&client.reviewGroupCreate===methods.review&&client.createGroup===methods.create&&client.openCreatedGroup===methods.open&&client.listChats===methods.list;
 let mounted=false,epoch=++revision,lifecycle=0,reading=false,notice="",choices:Readonly<GroupCreateChoices>|null=null,view:Readonly<GroupCreateReview>|null=null,reviewed=false,choiceDeadline=0,reviewDeadline=0,observedScope="",timer:ReturnType<typeof setTimeout>|undefined;
 let stopView=()=>{},stopWork=()=>{};
 const changed=()=>listeners.forEach(listener=>listener());
 const draft=()=>ledger.creationDrafts.get(accountId)??{title:"",userId:null,userLabel:null};
 const receipts=()=>ledger.creationReceipts.filter(r=>r.accountId===accountId);
 const busy=()=>work.busy(accountId)||receipts().some(r=>r.phase==="pending");
 const unknown=()=>receipts().some(r=>r.phase==="unknown");
 function invalidate(identity=false){if(identity)++lifecycle;epoch=++revision;choices=null;view=null;reviewed=false;clearTimeout(timer);changed();}
 const fresh=()=>mounted&&same()&&access().read&&observedScope===access().scope&&Date.now()<choiceDeadline&&!!choices?.choiceContext;
 const selected=()=>fresh()?choices?.items.find(row=>row.userId===draft().userId):undefined;
 const canChoose=()=>mounted&&same()&&access().read&&!reading&&!busy()&&!ledger.capacityBlocked();
 const canReview=()=>canChoose()&&fresh()&&!!selected()&&creationTitle(draft().title);
 const matches=(a:CreationAction)=>mounted&&same()&&access().read&&!reading&&!busy()&&!ledger.capacityBlocked()&&reviewed&&!!view?.canCreate&&!!view.context&&Date.now()<reviewDeadline&&a.revision===epoch&&a.scope===access().scope&&observedScope===a.scope&&a.accountId===accountId&&a.accountLabel===access().accountLabel&&a.title===view.title&&a.title===draft().title&&a.userId===view.userId&&a.userId===draft().userId&&a.userLabel===view.userLabel&&a.autoDeleteSeconds===view.autoDeleteSeconds&&a.kind===view.kind&&a.context===view.context;
 return {
  activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();stopView=work.watchView(id=>{if(id===accountId)invalidate();});stopWork=work.subscribe(id=>{if(id===accountId)changed();});ledger.listeners.add(changed);},
  subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
  snapshot:()=>({draft:draft(),choices:fresh()?choices:null,selected:selected()??null,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked()}),
  invalidate,canChoose,canReview,unknown,reviewMatches:matches,canSubmit:(a:CreationAction)=>matches(a)&&(!unknown()||a.newIntent===true),
  setTitle(title:string){ledger.creationDrafts.set(accountId,{...draft(),title});view=null;reviewed=false;epoch=++revision;changed();},
  select(userId:string){const row=choices?.items.find(item=>item.userId===userId);view=null;reviewed=false;epoch=++revision;if(!fresh()||!row){changed();return;}ledger.creationDrafts.set(accountId,{...draft(),userId,userLabel:row.label});view=null;reviewed=false;epoch=++revision;changed();},
  cancelReview(){view=null;reviewed=false;epoch=++revision;changed();},
  async choose(){if(!canChoose())return;invalidate();const identity=lifecycle,scope=access().scope,admitted=Date.now();let original=epoch;reading=true;notice="";changed();
   try{const response=await work.run(accountId,()=>{original=epoch;return methods.choices.call(client,{accountId});});
    if(!mounted||identity!==lifecycle||original!==epoch||!same()||!access().read||scope!==access().scope||Date.now()>=admitted+60_000)return;
    if(!validGroupCreateChoices(response,accountId))throw Error();
    choices=Object.freeze({...response,items:response.items.map(row=>Object.freeze({...row}))});observedScope=scope;choiceDeadline=admitted+60_000;
    // A prior harmless selection draft never auto-selects a fresh contact list.
    ledger.creationDrafts.set(accountId,{...draft(),userId:null});timer=setTimeout(()=>invalidate(),Math.max(0,choiceDeadline-Date.now()));
   }catch{if(mounted&&identity===lifecycle)notice="Could not read group creation contacts. Choose contact again.";}finally{reading=false;changed();}
  },
  async review():Promise<CreationAction|null>{if(!canReview()||!choices?.choiceContext)return null;
   const input={accountId,choiceContext:choices.choiceContext,userId:draft().userId!,title:draft().title},identity=lifecycle,scope=access().scope,originalChoiceDeadline=choiceDeadline,admitted=Date.now();let original=epoch;
   reading=true;view=null;reviewed=false;notice="";changed();
   try{const response=await work.run(accountId,()=>{original=epoch;return methods.review.call(client,input);});
    if(!mounted||identity!==lifecycle||original!==epoch||!same()||!access().read||scope!==access().scope||Date.now()>=admitted+60_000)return null;
    if(!validGroupCreateReview(response,input))throw Error();
    view=Object.freeze({...response});observedScope=scope;choiceDeadline=originalChoiceDeadline;reviewDeadline=admitted+60_000;reviewed=true;epoch=++revision;clearTimeout(timer);timer=setTimeout(()=>invalidate(),Math.max(0,reviewDeadline-Date.now()));
    if(!view.canCreate||!view.context||view.userLabel===null||view.autoDeleteSeconds===null||view.kind!=="basicGroup"){notice="Group creation is unavailable for this account or contact.";return null;}
    return Object.freeze({accountId,accountLabel:access().accountLabel,title:view.title,userId:view.userId,userLabel:view.userLabel,autoDeleteSeconds:view.autoDeleteSeconds,kind:view.kind,context:view.context,revision:epoch,scope,newIntent:false});
   }catch{if(mounted&&identity===lifecycle)notice="Could not review this group. Choose contact and review again.";return null;}finally{reading=false;changed();}
  },
  async perform(action:CreationAction):Promise<GroupCreationReceipt|null>{if(!matches(action)||unknown()&&!action.newIntent)return null;
   const scope=access().scope,identity=lifecycle,deadline=Math.min(reviewDeadline,Date.now()+60_000);
   const receipt=ledger.admitCreation({accountId,accountLabel:action.accountLabel,targetLabel:action.title,userLabel:action.userLabel,phase:"pending",notice:""});if(!receipt)return null;
   let original=epoch;ledger.notify();
   const current=()=>receipt.phase==="pending"&&mounted&&identity===lifecycle&&same()&&access().read&&scope===access().scope&&original===epoch&&Date.now()<deadline;
   const attemptTimer=setTimeout(()=>{if(receipt.phase==="pending"){receipt.phase="unknown";receipt.notice=UNKNOWN;ledger.notify();changed();}},Math.max(0,deadline-Date.now()));
   try{const result=await work.run(accountId,()=>{original=epoch;if(!current())throw Error();return methods.create.call(client,{accountId,context:action.context});});
    if(!current()||!validCreatedGroup(result,accountId))throw Error();
    receipt.phase="acknowledged";receipt.notice=ACK;openings.set(receipt,Object.freeze({thread:Object.freeze({...result.thread}),openContext:result.openContext,scope}));
   }catch(cause){receipt.phase=current()&&isGroupCreateRefusal(cause)?"refused":"unknown";receipt.notice=receipt.phase==="refused"?"The group was not created.":UNKNOWN;}
   finally{clearTimeout(attemptTimer);ledger.notify();changed();}
   return receipt;
  },
  async open(receipt:GroupCreationReceipt,prepare?:PrepareCreationNavigation):Promise<ThreadKey|null>{const opening=openings.get(receipt);if(!mounted||!same()||!access().read||receipt.phase!=="acknowledged"||!receipts().includes(receipt)||!opening||opening.scope!==access().scope||busy())return null;
   const identity=lifecycle,scope=access().scope;notice="";
   const current=()=>mounted&&identity===lifecycle&&same()&&access().read&&scope===access().scope&&receipt.phase==="acknowledged"&&receipts().includes(receipt)&&openings.get(receipt)===opening&&!busy();
   try{
    const navigate=prepare?await prepare(opening.thread):undefined;
    if(!current())throw Error();
    const result=await methods.open.call(client,{accountId,openContext:opening.openContext});
    if(!current()||!validCreatedGroup(result,accountId,true)||result.thread.accountId!==opening.thread.accountId||result.thread.chatId!==opening.thread.chatId||result.thread.topicId!==opening.thread.topicId)throw Error();
    // No await or row lookup may follow this final original-row validation.
    navigate?.();return Object.freeze({...result.thread});
   }catch{notice="Creation is acknowledged. This saved group cannot be opened in the current connection.";changed();return null;}
  },
  openNavigationFailed(){notice="Creation is acknowledged. This saved group cannot be opened in the current connection.";changed();},
  dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
 };
}
