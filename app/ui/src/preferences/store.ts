import { defaultChatAppearance } from "./appearance";
import type { CoreClient } from "../core";
import { defaultAutoDownloadPreferences, defaultMediaCacheMiB,defaultNotificationChatKinds,defaultPreferences,defaultQuietHours,defaultTrayPreferences,samePreferences,validPreferences,normalizePreferencesView,type AppPreferences,type PreferencesView } from "./model";
export type PreferencesNotice = "Could not read app preferences. Save is disabled." | "Read latest preferences before saving."
  | "Preferences changed elsewhere. Reread latest before saving." | "The save response was lost. Reread latest before saving."
  | "Latest preferences loaded. Review your draft before saving." | "Preferences saved." | "Could not watch app preferences. Close and reopen the app." | "";
export interface PreferencesState {
  committed:PreferencesView|null;draft:AppPreferences;open:boolean;watching:boolean;ready:boolean;reading:boolean;saving:boolean;
  baseRevision:string|null;needsReview:boolean;edited:boolean;notice:PreferencesNotice;
}
export class PreferencesStore {
  private state:PreferencesState={committed:null,draft:{...defaultPreferences},open:false,watching:false,ready:false,reading:false,saving:false,
    baseRevision:null,needsReview:false,edited:false,notice:""};
  private listeners=new Set<()=>void>();private run=0;private active=false;private generation=0;private dirty=false;private running=false;private reviewOnRead=false;
  // Revisions are ordered within one authority only. A transport reset may attach
  // to another App/DB; keep its predecessor visible until a valid new read.
  private authorityEpoch=0;private committedEpoch:number|null=null;
  constructor(private client:CoreClient){}
  snapshot=()=>this.state;
  subscribe=(listener:()=>void)=>{this.listeners.add(listener);return()=>{this.listeners.delete(listener);};};
  private update(change:Partial<PreferencesState>){this.state={...this.state,...change};this.listeners.forEach(listener=>listener());}
  private accept(value:PreferencesView,acknowledge=false){
    const newAuthority=this.committedEpoch!==this.authorityEpoch;
    const previous=newAuthority?null:this.state.committed;
    if(previous&&BigInt(value.revision)<BigInt(previous.revision))return;
    if(previous&&value.revision===previous.revision&&!samePreferences(value.preferences,previous.preferences))throw Error("inconsistent preferences revision");
    const committed={revision:value.revision,preferences:structuredClone(value.preferences)};
    this.committedEpoch=this.authorityEpoch;
    const change:Partial<PreferencesState>={committed,ready:true};
    if(!this.state.open||!this.state.edited){Object.assign(change,{draft:structuredClone(value.preferences),baseRevision:value.revision,needsReview:false,
      notice:acknowledge?"Latest preferences loaded. Review your draft before saving.":previous?.revision===value.revision?this.state.notice:""});}
    else if(acknowledge){Object.assign(change,{baseRevision:value.revision,needsReview:false,notice:"Latest preferences loaded. Review your draft before saving."});}
    else if(newAuthority||(this.state.baseRevision!==value.revision&&!samePreferences(this.state.draft,value.preferences))){
      Object.assign(change,{needsReview:true,notice:this.state.baseRevision===null?"Read latest preferences before saving.":"Preferences changed elsewhere. Reread latest before saving."});
    }
    this.update(change);
  }
  connect(){
    const run=++this.run;this.active=true;this.update({watching:false,ready:false});let stop:(()=>void)|undefined;
    void(async()=>{try{
      const unsubscribe=await this.client.subscribe(change=>{
        if(!this.active||run!==this.run)return;
        if(change.kind==="reset"){
          ++this.authorityEpoch;this.reviewOnRead=false;
          this.update({saving:false,needsReview:this.state.open&&this.state.edited,
            notice:this.state.open&&this.state.edited?"Read latest preferences before saving.":this.state.notice});
        }
        if(change.kind==="preferences"||change.kind==="reset"){++this.generation;this.update({ready:false});this.requestRead();}
        if(change.kind==="storageUnavailable"){++this.generation;this.update({ready:false,notice:"Could not read app preferences. Save is disabled."});}
      });
      if(!this.active||run!==this.run){unsubscribe();return;}stop=unsubscribe;this.update({watching:true});this.requestRead();
    }catch{if(this.active&&run===this.run)this.update({watching:false,ready:false,notice:"Could not watch app preferences. Close and reopen the app."});}})();
    return()=>{if(run===this.run){this.active=false;++this.run;++this.generation;this.dirty=false;}stop?.();};
  }
  private requestRead(){this.dirty=true;void this.drain();}
  private async drain(){
    if(!this.active||!this.state.watching||this.running||!this.dirty)return;
    this.running=true;this.dirty=false;const run=this.run,generation=this.generation;this.update({reading:true});
    try{
      const value=normalizePreferencesView(await this.client.getAppPreferences({}));
      if(!this.active||run!==this.run||generation!==this.generation)return;
      if(!value)throw Error("invalid preferences");
      const acknowledge=this.reviewOnRead;this.reviewOnRead=false;this.accept(value,acknowledge);
    }catch{if(this.active&&run===this.run&&generation===this.generation)this.update({ready:false,notice:"Could not read app preferences. Save is disabled."});}
    finally{this.running=false;if(this.active){if(this.dirty)void this.drain();else this.update({reading:false});}}
  }
  open=()=>{const committed=this.state.committed;this.update({open:true,draft:structuredClone(committed?.preferences??defaultPreferences),baseRevision:committed?.revision??null,
    edited:false,needsReview:false,notice:this.state.ready?"":this.state.notice});};
  edit=(change:Partial<AppPreferences>)=>{if(this.state.saving)return;const draft={...this.state.draft,...change};if(validPreferences(draft))this.update({draft:structuredClone(draft),edited:true});};
  defaults=()=>{
    const draft=this.state.draft;
    const saved=this.state.committed?.preferences.notifications;
    this.edit({...defaultPreferences,
      notifications:{...defaultPreferences.notifications,
        ...(draft.notifications.quietHours || saved?.quietHours ? {quietHours:defaultQuietHours} : {}),
        ...(draft.notifications.chatKinds || saved?.chatKinds ? {chatKinds:defaultNotificationChatKinds} : {}),
        ...(draft.notifications.mentionMuted !== undefined || saved?.mentionMuted !== undefined ? {mentionMuted:false} : {})},
      ...(draft.appearance ? {appearance:{...defaultChatAppearance}} : {}),
      ...(draft.streamerMode === undefined ? {} : {streamerMode:false}),
      ...(draft.sendWithCtrlEnter === undefined ? {} : {sendWithCtrlEnter:false}),
      ...(draft.markReadOnOpen === undefined ? {} : {markReadOnOpen:false}),
      ...(draft.trackLastSeen !== undefined || this.state.committed?.preferences.trackLastSeen !== undefined ? {trackLastSeen:false} : {}),
      ...(draft.mediaCacheMiB !== undefined || this.state.committed?.preferences.mediaCacheMiB !== undefined
        ? {mediaCacheMiB:defaultMediaCacheMiB} : {}),
      ...(draft.autoDownload || this.state.committed?.preferences.autoDownload ? {autoDownload:defaultAutoDownloadPreferences} : {}),
      ...(draft.tray || this.state.committed?.preferences.tray ? {tray:defaultTrayPreferences} : {})});
  };
  toggleStreamer=()=>{
    const state=this.state;
    if(state.open||!state.committed||!state.watching||!state.ready||state.reading||state.saving||state.needsReview)return;
    this.edit({streamerMode:!state.committed.preferences.streamerMode});
    void this.save();
  };
  reread=()=>{if(!this.state.watching||this.state.saving)return;this.reviewOnRead=true;this.update({ready:false});this.requestRead();};
  cancel=()=>{if(this.state.saving)return;this.update({open:false,draft:structuredClone(this.state.committed?.preferences??defaultPreferences),baseRevision:this.state.committed?.revision??null,
    edited:false,needsReview:false,notice:""});this.requestRead();};
  canSave=()=>{const state=this.state;return state.committed!==null&&state.watching&&state.ready&&!state.reading&&!state.saving&&!state.needsReview
    &&state.baseRevision!==null&&BigInt(state.baseRevision)<18446744073709551615n&&state.baseRevision===state.committed.revision
    &&!samePreferences(state.draft,state.committed.preferences);};
  save=async()=>{
    if(!this.canSave())return;const expectedRevision=this.state.baseRevision!,preferences=structuredClone(this.state.draft),run=this.run,authorityEpoch=this.authorityEpoch;
    this.update({saving:true,notice:""});
    try{
      const result=normalizePreferencesView(await this.client.saveAppPreferences({expectedRevision,preferences}));
      if(!this.active||run!==this.run||authorityEpoch!==this.authorityEpoch)return;
      if(!result||BigInt(result.revision)!==BigInt(expectedRevision)+1n||!samePreferences(result.preferences,preferences))throw Error("invalid save response");
      this.accept(result);
      if(this.state.committed?.revision===result.revision){this.update({draft:structuredClone(result.preferences),baseRevision:result.revision,edited:false,needsReview:false,notice:"Preferences saved."});}
      else this.update({needsReview:true,notice:"Preferences changed elsewhere. Reread latest before saving."});
    }catch(cause){
      if(this.active&&run===this.run&&authorityEpoch===this.authorityEpoch){const conflict=cause!==null&&typeof cause==="object"&&"code" in cause&&cause.code==="conflict";
        this.update({ready:false,needsReview:true,notice:conflict?"Preferences changed elsewhere. Reread latest before saving.":"The save response was lost. Reread latest before saving."});this.requestRead();}
    }finally{if(this.active&&run===this.run&&authorityEpoch===this.authorityEpoch)this.update({saving:false});}
  };
}
