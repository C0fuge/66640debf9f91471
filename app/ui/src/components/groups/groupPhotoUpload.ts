import type { CoreClient,GroupPhotoUploadView,PhotoSelection,ThreadKey } from "../../core";
import { decodePhotoBase64,exactPhotoUploadCapability,genuinePhotoWrappers,photoUploadMethods,validPhotoUploadFailure,validPhotoChunk,validPhotoSelection,validPhotoUploadView } from "../../core/groupPhotoUpload";
import { chatSettingsWork } from "../chatSettingsWork";
import { failureCode,threadId } from "../thread/shared";
import { groupActionLedger } from "./groupActionLedger";
import type { PhotoAccess } from "./groupPhoto";
export type UploadAccess=PhotoAccess&{upload:boolean};
export const photoUploadAvailable=(client:CoreClient,access:PhotoAccess,api:{major:number;minor:number}|null|undefined,capability:unknown)=>access.read&&access.set&&api?.major===1&&Number.isSafeInteger(api.minor)&&api.minor>=8&&exactPhotoUploadCapability(capability)&&genuinePhotoWrappers(client);
export type PhotoUploadAction=Readonly<GroupPhotoUploadView&{accountLabel:string;targetTitle:string;revision:number;scope:string;deadline:number;image:string;newIntent:boolean}>;
type Draft={selection:Readonly<PhotoSelection>|null;requestKey:string|null;scope:string;uncertain:boolean;blob:Blob|null};
const drafts=new WeakMap<CoreClient,Map<string,Draft>>();let revision=0;
function retained(client:CoreClient,key:string){let all=drafts.get(client);if(!all){all=new Map();drafts.set(client,all);}let draft=all.get(key);if(!draft){draft={selection:null,requestKey:null,scope:"",uncertain:false,blob:null};all.set(key,draft);}return draft;}
export async function readSelectedPhoto(client:CoreClient,selection:PhotoSelection,current:()=>boolean):Promise<Blob>{
 if(!validPhotoSelection(selection,selection.thread)||selection.state!=="ready"||selection.size===null)throw {code:"conflict"};const total=selection.size,bytes=new Uint8Array(total);
 for(let offset=0;offset<total;){if(!current())throw {code:"conflict"};const length=Math.min(65536,total-offset),chunk=await client.readGroupPhotoSelection({thread:selection.thread,selection:selection.selection,offset,length});
  if(!current()||!validPhotoChunk(chunk,selection.selection,offset,length)||chunk.total!==total)throw {code:"conflict"};const decoded=decodePhotoBase64(chunk.bytesBase64);if(!decoded||decoded.length!==length)throw {code:"conflict"};bytes.set(decoded,offset);offset+=length;}
 return new Blob([bytes],{type:"image/png"});
}
export async function decodeSelectedPhoto(blob:Blob,width:number,height:number):Promise<string>{
 if(blob.size<1||blob.size>1048576||!Number.isSafeInteger(width)||width<160||width>1024||height!==width)throw {code:"unsupported"};
 const url=URL.createObjectURL(blob),image=new Image();try{image.src=url;await image.decode();if(!image.complete||image.naturalWidth!==width||image.naturalHeight!==height)throw {code:"conflict"};return url;}catch{URL.revokeObjectURL(url);throw {code:"unsupported"};}
}
export function groupPhotoUploadSession(client:CoreClient,original:ThreadKey,access:()=>UploadAccess,decode=decodeSelectedPhoto){
 const thread=Object.freeze({...original}),key=threadId(thread),draft=retained(client,key),ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
 const methods=Object.fromEntries(photoUploadMethods.map(name=>[name,client[name]])) as Pick<CoreClient,typeof photoUploadMethods[number]>;
 const same=()=>photoUploadMethods.every(name=>client[name]===methods[name]);
 let mounted=false,lifecycle=0,epoch=++revision,reading=false,notice="",image:string|null=null,view:Readonly<GroupPhotoUploadView>|null=null,review:PhotoUploadAction|null=null,deadline=0,scope="",timer:ReturnType<typeof setTimeout>|undefined,stopView=()=>{},stopWork=()=>{},stopLedger=()=>{};
 const changed=()=>listeners.forEach(listener=>listener());
 const receipts=()=>ledger.receipts.filter(r=>r.field==="photo"&&threadId(r.thread)===key);
 const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(r=>r.thread.accountId===thread.accountId&&r.phase==="pending");
 const unknown=()=>receipts().some(r=>r.phase==="unknown");
 function cancelReview(){review=null;epoch=++revision;changed();}
 function invalidate(lost=false){if(lost)++lifecycle;view=null;deadline=0;scope="";clearTimeout(timer);cancelReview();}
 const authority=()=>mounted&&same()&&access().upload;
 const originalSelection=()=>draft.scope===access().scope&&draft.selection?.state==="ready";
 const ready=()=>authority()&&originalSelection()&&!!image&&!reading&&!busy()&&!ledger.capacityBlocked();
 const currentReview=(action:PhotoUploadAction)=>!!action&&ready()&&review!==null&&action.revision===epoch&&action.selection===draft.selection?.selection&&action.context===view?.context&&action.operation===view?.operation&&action.scope===scope&&scope===access().scope&&action.deadline===deadline&&Date.now()<deadline&&action.image===image&&action.accountLabel===access().accountLabel&&action.targetTitle===view?.title&&["name","size","width","height","title","kind","current"].every(field=>action[field as keyof GroupPhotoUploadView]===view?.[field as keyof GroupPhotoUploadView])&&threadId(action.thread)===key;
 async function display(selected:PhotoSelection,identity:number,originalEpoch:number){
  const current=()=>mounted&&identity===lifecycle&&originalEpoch===epoch&&same()&&access().upload&&draft.scope===access().scope&&draft.selection?.selection===selected.selection;
  const blob=draft.blob??await readSelectedPhoto(client,selected,current);if(!current())return;const loaded=await decode(blob,selected.width!,selected.height!);if(!current()){URL.revokeObjectURL(loaded);return;}if(image)URL.revokeObjectURL(image);draft.blob=blob;image=loaded;
 }
 const sameMetadata=(selected:PhotoSelection)=>!draft.selection||["name","size","width","height"].every(field=>{const key=field as "name"|"size"|"width"|"height";return draft.selection![key]===null||draft.selection![key]===selected[key];});
 function adopt(selected:PhotoSelection){draft.selection=Object.freeze({...selected,thread:Object.freeze({...selected.thread})});draft.uncertain=false;if(selected.state==="failed")safeFailure();}
 const safeFailure=()=>{notice="The selected image is unavailable. Choose a supported image or check the original selection.";};
 return {activate(){if(mounted)return;mounted=true;++lifecycle;stopView=work.watchView(account=>{if(account===thread.accountId)invalidate();});stopWork=work.subscribe(account=>{if(account===thread.accountId)changed();});const watch=()=>{if(review&&!currentReview(review))cancelReview();changed();};ledger.listeners.add(watch);stopLedger=()=>ledger.listeners.delete(watch);
   // Retained local bytes may be decoded again; reopening never reads a source or
   // recovers a chooser, native preview, proof or mutation automatically.
   if(draft.blob&&draft.selection?.state==="ready"&&draft.scope===access().scope){const identity=lifecycle,originalEpoch=epoch;reading=true;void display(draft.selection,identity,originalEpoch).catch(safeFailure).finally(()=>{reading=false;changed();});}},
  subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},invalidate,cancelReview,unknown,
  snapshot:()=>({selection:draft.selection,image,reading,busy:busy(),notice,uncertain:draft.uncertain,requestKey:draft.requestKey,review,capacityBlocked:ledger.capacityBlocked()}),
  canChoose:()=>authority()&&!reading&&!busy()&&!draft.uncertain&&!['choosing','copying'].includes(draft.selection?.state??""),
  canRecover:()=>authority()&&!reading&&!busy()&&draft.requestKey!==null&&draft.scope===access().scope,
  canCancel:()=>authority()&&!reading&&!busy()&&draft.scope===access().scope&&!!draft.selection&&['choosing','copying','ready'].includes(draft.selection.state),
  canReview:ready,reviewMatches:currentReview,canSubmit:(action:PhotoUploadAction)=>currentReview(action)&&(!unknown()||action.newIntent===true),
  async choose(){if(!this.canChoose())return;work.invalidateViews(thread.accountId);invalidate();const identity=lifecycle,originalEpoch=epoch,originalScope=access().scope;
   if(image)URL.revokeObjectURL(image);image=null;draft.blob=null;draft.selection=null;draft.requestKey=crypto.randomUUID().replaceAll("-","");draft.scope=originalScope;draft.uncertain=true;const requestKey=draft.requestKey;reading=true;notice="";changed();
   try{const selected=await methods.startGroupPhotoSelection.call(client,{thread,requestKey});if(!mounted||identity!==lifecycle||originalEpoch!==epoch||!same()||!access().upload||originalScope!==access().scope)return;if(!validPhotoSelection(selected,thread))throw {code:"internal"};adopt(selected);if(selected.state==="ready")await display(draft.selection!,identity,originalEpoch);
   }catch{safeFailure();}finally{reading=false;changed();}},
  async recover(){if(!this.canRecover())return;invalidate();const identity=lifecycle,originalEpoch=epoch;reading=true;notice="";changed();
   try{const selected=await methods.getGroupPhotoSelection.call(client,{thread,requestKey:draft.requestKey!});if(!mounted||identity!==lifecycle||originalEpoch!==epoch||!same()||!access().upload||draft.scope!==access().scope)return;if(selected===null){draft.uncertain=true;safeFailure();return;}if(!validPhotoSelection(selected,thread,draft.selection?.selection)||!sameMetadata(selected))throw {code:"internal"};adopt(selected);if(selected.state==="ready")await display(draft.selection!,identity,originalEpoch);
   }catch{safeFailure();}finally{reading=false;changed();}},
  async cancelSelection(){if(!this.canCancel())return;const selected=draft.selection!,originalScope=draft.scope,identity=lifecycle;invalidate();reading=true;changed();
   try{const value=await (selected.state==="ready"?methods.discardGroupPhotoSelection:methods.cancelGroupPhotoSelection).call(client,{thread,selection:selected.selection});if(!mounted||identity!==lifecycle||originalScope!==access().scope||!same())return;if(!validPhotoSelection(value,thread,selected.selection)||!sameMetadata(value))throw {code:"internal"};adopt(value);if(value.state==="cancelled"){draft.blob=null;if(image)URL.revokeObjectURL(image);image=null;}}catch{draft.uncertain=true;safeFailure();}finally{reading=false;changed();}},
  async review():Promise<PhotoUploadAction|null>{if(!ready())return null;invalidate();const identity=lifecycle,originalScope=access().scope,selected=draft.selection!,admitted=Date.now();let originalEpoch=epoch;reading=true;notice="";changed();
   try{const value=await work.run(thread.accountId,()=>{originalEpoch=epoch;return methods.previewGroupPhotoUpload.call(client,{thread,selection:selected.selection});});
    if(!mounted||identity!==lifecycle||originalEpoch!==epoch||!same()||!access().upload||originalScope!==access().scope||Date.now()>=admitted+600000)return null;
    if(!validPhotoUploadView(value,thread,selected.selection)||value.name!==selected.name||value.size!==selected.size||value.width!==selected.width||value.height!==selected.height||!image)throw {code:"internal"};
    const detached=structuredClone(value);Object.freeze(detached.thread);view=Object.freeze(detached);scope=originalScope;deadline=admitted+600000;epoch=++revision;
    review=Object.freeze({...view,accountLabel:access().accountLabel,targetTitle:view.title,revision:epoch,scope,deadline,image,newIntent:false});timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));return review;
   }catch{notice="Upload review is unavailable. Check support, the selected image and available capacity.";return null;}finally{reading=false;changed();}},
  async perform(action:PhotoUploadAction){if(!currentReview(action)||unknown()&&action.newIntent!==true)return;const identity=lifecycle,originalScope=scope,originalDeadline=deadline,selection=action.selection,context=action.context;
   const receipt=ledger.admit({thread,field:"photo",operation:action.operation,accountLabel:action.accountLabel,targetLabel:action.targetTitle,phase:"pending",notice:""});if(!receipt)return;ledger.notify();let originalEpoch=epoch;
   const current=()=>mounted&&identity===lifecycle&&originalEpoch===epoch&&same()&&access().upload&&originalScope===access().scope&&Date.now()<originalDeadline;
   try{if(!current())throw {code:"conflict"};const result=await work.run(thread.accountId,()=>{originalEpoch=epoch;if(!current())throw {code:"conflict"};return methods.uploadGroupPhoto.call(client,{thread,selection,context});});
    if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true};receipt.phase="acknowledged";receipt.notice="Telegram acknowledged the upload; a fresh group read shows the acknowledged new current photo.";
   }catch(cause){const failure=cause as {groupPhotoUpload?:unknown;retrySafe?:unknown;outcomeUnknown?:unknown},detail=failure?.retrySafe===false&&failure?.outcomeUnknown!==true&&validPhotoUploadFailure(failure?.groupPhotoUpload)?failure.groupPhotoUpload:null,code=failureCode(cause);const prefinal=detail!==null;
    receipt.phase=!current()||!prefinal&&(!code||code==="unavailable"||(cause as {outcomeUnknown?:boolean})?.outcomeUnknown===true)?"unknown":"refused";
    receipt.notice=receipt.phase==="unknown"?"The group photo may have changed. This outcome remains unknown and is not retried. Another upload requires a separate new action and fresh review.":detail?.phase==="upload_only"?"This attempt did not change the group photo. Temporary uploaded bytes may remain. This attempt cannot be retried.":"Upload was refused. Deliberately choose or review an image for a separate new action.";
   }finally{draft.blob=null;if(image)URL.revokeObjectURL(image);image=null;invalidate();ledger.notify();changed();}},
  dispose(){mounted=false;++lifecycle;invalidate();if(image)URL.revokeObjectURL(image);image=null;stopView();stopWork();stopLedger();listeners.clear();},
 };
}
