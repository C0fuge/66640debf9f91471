import { observePinnedAdmissions } from "../../core/pinnedOrder";
import type { CoreClient,OwnProfileChange,OwnProfileEditView,OwnProfileReview } from "../../core";
import { ownProfileAfter,ownProfileChanges,ownProfileFields,ownProfileToken,preserveOwnProfile,validOwnProfileChange,validOwnProfileEdit,validOwnProfileReview } from "../../core/ownProfile";
import { failureText } from "../thread/shared";
import { userWork } from "./userControls";
export function ownProfileEditor(client:CoreClient,accountId:string,userId:string){
  const ledger=userWork(client);return ledger.ownProfileEditor(accountId,userId,()=>{let epoch=0,requested=false,busy=false,view:OwnProfileEditView|null=null,review:OwnProfileReview|null=null,change=preserveOwnProfile(),stale=false,notice="";
  const discard=(context:unknown)=>{if(ownProfileToken(context))void client.discardOwnProfileUpdate({accountId,context}).catch(()=>{});};
  const revoke=()=>{discard(view?.context);discard(review?.context);if(view)view={...view,context:null,canEdit:false};review=null;};
  return {
    snapshot:()=>({requested,busy,view,review,change:structuredClone(change),stale,notice}),
    start(){requested=true;notice="";},
    invalidate(){++epoch;revoke();stale=true;notice="Previous profile fields. Read again before another change.";},
    close(){const opened=requested;++epoch;revoke();requested=false;view=null;change=preserveOwnProfile();stale=false;notice="";return opened;},
    edit(next:OwnProfileChange){if(busy||review)return;change=structuredClone(next);notice="";},
    canReview(){return !busy&&!stale&&view?.canEdit===true&&ownProfileToken(view.context)&&view.profile!==null&&validOwnProfileChange(change)&&ownProfileChanges(view.profile,ownProfileAfter(view.profile,change)).length>0;},
    async read(current:()=>boolean){if(busy||ledger.writing(accountId)||!current())return;const original=++epoch;revoke();view=null;review=null;change=preserveOwnProfile();busy=true;stale=false;notice="";
      try{const value=await ledger.ownProfileRead(accountId,userId);
        if(original!==epoch||!current()){discard(value.context);return;}
        if(!validOwnProfileEdit(value,accountId)||value.userId!==null&&value.userId!==userId){discard(value.context);throw {code:"internal"};}view=value;
        if(!value.canEdit)notice="Own profile editing is unavailable for this observation.";
      }catch(cause){if(original===epoch&&current())notice=failureText(cause);}finally{busy=false;}
    },
    async confirm(current:()=>boolean){if(busy||stale||!view?.canEdit||view.profile===null||!ownProfileToken(view.context)||!validOwnProfileChange(change)||!current())return;
      const before=structuredClone(view.profile),patch=structuredClone(change),context=view.context,after=ownProfileAfter(before,patch);if(!ownProfileChanges(before,after).length)return;
      const original=++epoch;view={...view,context:null,canEdit:false};busy=true;notice="";
      try{const value=await ledger.ownProfileReview(accountId,context,patch,userId);
        if(original!==epoch||!current()){discard(value.context);return;}
        if(!validOwnProfileReview(value,accountId,userId)||value.context===context||ownProfileFields.some(key=>value.before[key]!==before[key]||value.after[key]!==after[key])){discard(value.context);throw {code:"internal"};}
        review=structuredClone(value);
      }catch(cause){discard(context);if(original===epoch&&current()){stale=true;notice=failureText(cause);}}finally{busy=false;}
    },
    cancelReview(){++epoch;discard(review?.context);review=null;stale=true;notice="Previous profile fields. Read again before another change.";},
    async submit(current:()=>boolean){if(busy||!review||!current())return;const context=review.context,label=review.accountLabel;review=null;view=null;change=preserveOwnProfile();stale=true;busy=true;notice="";++epoch;
      try{await ledger.ownProfileFinal(accountId,userId,context,label);}catch(cause){discard(context);notice=failureText(cause);}finally{busy=false;}
    },
  };});
}
export function watchOwnProfileEditor(client:CoreClient,accountId:string,userId:string,session:ReturnType<typeof ownProfileEditor>,changed:()=>void,available:()=>boolean){
  let ownAdmissionEvent=false,watching=false,failed=false,disposed=false,stop:(()=>void)|undefined;
  const unpinned=typeof client.reviewPinnedOrder==="function"?observePinnedAdmissions(client.reviewPinnedOrder,(id,method)=>{if(!disposed&&(id===null||id===accountId)&&(method==="reviewPinnedOrder"||method==="reorderPinnedChats")){session.invalidate();changed();}}):()=>{};
  const ledger=userWork(client),unwatch=ledger.subscribe((id,write,source)=>{if(!disposed&&id===accountId){if(write&&source!=="ownProfile")session.invalidate();changed();}});
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(disposed)return;
    if(change.kind==="profileInvalidated"&&change.accountId===accountId&&change.userId===userId&&session.snapshot().busy&&ownAdmissionEvent){ownAdmissionEvent=false;return;}
    if(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===accountId
      ||change.kind==="profileInvalidated"&&change.accountId===accountId&&change.userId===userId){session.invalidate();changed();}
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();}
  catch{if(!disposed){failed=true;session.invalidate();changed();}}})();
  const current=()=>!disposed&&watching&&available();
  async function run(method:"read"|"confirm"|"submit"){if(!current()||session.snapshot().busy)return;ownAdmissionEvent=true;const pending=session[method](current);changed();try{await pending;}finally{ownAdmissionEvent=false;changed();}}
  return {snapshot:()=>({watching,failed}),read:()=>run("read"),confirm:()=>run("confirm"),submit:()=>run("submit"),dispose(){disposed=true;watching=false;session.invalidate();stop?.();unwatch();unpinned();}};
}
