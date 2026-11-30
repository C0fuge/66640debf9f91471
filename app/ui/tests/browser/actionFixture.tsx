import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import type { AccountSummary, Attachment, ChatSummary, CoreChange, CoreClient, CoreRequest, FileStage, MediaSearchPage, MemberPage, MemberPreview, Message, PinnedPage, PinnedPreview, PluginSummary, ProfileSummary, ProfileView, ThreadKey, TopicPage, TopicSummary, AppPreferences } from "../../src/core";
import "../../src/styles.css";

const plugin: PluginSummary = { pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running", authMethods: [], settingsSchema: null,
  capabilities: { edit: true, "send.entities": true, delete: true, "delete.for_me": false, pin: true, unpin: true } };
const accounts: AccountSummary[] = ["Alpha", "Beta"].map(accountId => ({ accountId, label: accountId, pluginId: "fixture", enabled: true, phase: "running" as const, state: "connected", reconnecting: false }));
const listeners = new Set<(event: CoreChange) => void>();
let subscriptionMode: "normal" | "hold" | "error" = "normal";
const heldSubscriptions: {resolve:()=>void;reject:(cause:unknown)=>void}[] = [];
const calls: CoreRequest[] = [];
const sends: CoreRequest[] = [];
const pinnedCalls: CoreRequest[] = [];
let appPreferences=defaultPreferencesView();const preferencesCalls:CoreRequest[]=[];
let preferencesMode:"normal"|"lost"|"conflict"|"hold"="normal",releasePreferences:(()=>void)|undefined;
let preferenceReadMode:"normal"|"hold"|"error"|"corrupt"="normal",releasePreferenceRead:(()=>void)|undefined;
let accountsVisible=true;
function publishPreferences(){listeners.forEach(listener=>listener({kind:"preferences"}));}
const topicCalls:CoreRequest[]=[];const getTopicCalls:CoreRequest[]=[];const topicHistoryCalls:ThreadKey[]=[];
const forumPosting=new Map<string,boolean|null>();const forums=new Set<string>();const topicCache=new Map<string,TopicSummary[]>();
let nextTopics:"normal"|"hold"|"error"|"foreign"|"empty"="normal",releaseTopics:(()=>void)|undefined;
let nextTopicGet:"normal"|"hold"|"error"="normal",releaseTopicGet:(()=>void)|undefined;
function topic(accountId:string,id:string,title:string,closed=false):TopicSummary{
  return {thread:{accountId,chatId:"chat",topicId:id},title,iconEmoji:"💬",iconCustomEmojiId:null,iconColor:0,
    isGeneral:false,pinned:false,closed,hidden:false,unreadCount:"9223372036854775807",unreadMentions:"0",unreadReactions:"0",
    lastMessageAt:"0",lastMessagePreview:"Literal <topic preview>"};
}
function publishTopics(accountId:string){listeners.forEach(listener=>listener({kind:"topics",accountId,chatId:"chat"}));}
const memberCalls: CoreRequest[] = [];
let nextMembers:"normal"|"hold"|"error"|"foreign"|"empty"|"short"|"many"="normal";
let releaseMembers:(()=>void)|undefined;
const chatScopes=new Map<string,{kind:string;topicId:string|null}>();
const mediaCalls: CoreRequest[] = [];
let nextMedia: "normal" | "hold" | "error" | "foreign" | "empty" | "short" = "normal";
let releaseMedia:(()=>void)|undefined;
let mediaTextVariant: "plain" | "spoiler" | "entities" | "text" = "plain";
const profileCalls: CoreRequest[] = [];
let nextProfile: "normal" | "hold" | "error" | "foreign" | "nullable" | "null" = "normal";
let releaseProfile: (() => void) | undefined;
async function profileRead(request: CoreRequest, accountId: string, kind: "owner" | "sender"): Promise<ProfileView> {
  profileCalls.push(structuredClone(request));
  const mode = nextProfile; nextProfile = "normal";
  const profile: ProfileSummary = { userId: kind + "-private-id", displayName: accountId + " " + kind + " <profile>",
    firstName: accountId, lastName: null, username: "fixture_user", phone: "+70000000000", bio: "Literal <script>alert('bio')</script> & 😀",
    birthday: "--02-29", isBlocked: false, isContact: true, isPremium: null,
    commonChatsCount: "18446744073709551615", status: {state:"offline",lastSeenAt:"0",until:null} };
  if (mode === "nullable") Object.assign(profile, { displayName: "", firstName:null, username:null, phone:null, bio:null,
    birthday:null, isBlocked:null, isContact:null, commonChatsCount:null, status:null });
  if (mode === "hold") await new Promise<void>(resolve => { releaseProfile = resolve; });
  if (mode === "error") throw {code:"unsupported",message:"sensitive profile fixture"};
  if (mode === "null") return {accountId,profile:null} as unknown as ProfileView;
  return {accountId:mode === "foreign" ? "foreign" : accountId,profile};
}
const pinnedAttachments = new Map<string, Attachment>();
let nextPinned: "normal" | "hold" | "error" | "foreign" | "empty" = "normal";
let releasePinned: (() => void) | undefined;
let next: "normal" | "unknown" | "hold" = "normal";
let release: (() => void) | undefined;
let historyAvailable = true;
const records = new Map<string, Message[]>();
let contrastOriginal: Message[] | null = null;
for (const account of accounts) {
  records.set(account.accountId, [
    { rowKey: "1", messageId: "outgoing", topicId: null, direction: "out", senderName: null, sentAt: "0", text: account.accountId + " original 😀", entities: [{ type: "bold", offset: 0, length: 5 }], mediaKind: null, edited: false, deleted: false, delivery: "sent", replyTo: null },
    { rowKey: "2", messageId: "incoming", topicId: "topic-1", direction: "in", senderName: "Fixture sender", sentAt: "1", text: account.accountId + " incoming", entities: [], mediaKind: null, edited: false, deleted: false, delivery: null, replyTo: null },
    { rowKey: "3", messageId: "local:fixture", topicId: null, direction: "out", senderName: null, sentAt: "2", text: "Provisional", entities: [], mediaKind: null, edited: false, deleted: false, delivery: "sending", replyTo: null },
  ]);
}
function publish(accountId: string) { listeners.forEach(listener => listener({ kind: "account", accountId })); }
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "chat", topicId: chatScopes.get(accountId)?.topicId??null }, title: accountId + " chat", kind: chatScopes.get(accountId)?.kind??"group", archived: false, pinned: false, muted: false,
    isForum: forums.has(accountId)?true:null, canPost: forumPosting.has(accountId)?forumPosting.get(accountId)!:true, unreadCount: 0, markedUnread: false, lastMessageAt: "0", lastMessagePreview: "Synthetic conversation", lastMessageKind: null };
}
async function mutate(request: CoreRequest, effect: () => void) {
  calls.push(structuredClone(request));
  const mode = next; next = "normal";
  if (mode === "hold") await new Promise<void>(resolve => { release = resolve; });
  effect();
  if (mode === "unknown") throw { code: "unavailable", outcomeUnknown: true, message: "sensitive fixture payload" };
  const params = request.params as { thread: ThreadKey };
  publish(params.thread.accountId);
  return null;
}
function target(thread: ThreadKey, messageId: string) {
  const message = records.get(thread.accountId)!.find(row => row.messageId === messageId)!;
  if (!message || message.topicId !== thread.topicId) throw new Error("Wrong fixture target");
  return message;
}
const unused = async () => { throw new Error("Unexpected fixture operation"); };
function pinnedPage(thread: ThreadKey, cursor: string | null): PinnedPage {
  const next = JSON.stringify([thread.accountId, thread.chatId, thread.topicId, "pins-next"]);
  if (cursor !== null && cursor !== next) throw {code:"invalid_request"};
  const message: PinnedPreview = {messageId:thread.accountId+(cursor===null?"-pin-first":"-pin-last"),
    topicId:thread.topicId, direction:"in", sentAt:"0", senderName:"Pinned sender", entities:[],
    text:cursor===null?thread.accountId+" pinned <script> & literal 😀":null,
    mediaKind:cursor===null?null:"document",attachment:cursor===null?null:{kind:"document",name:"report <pin>.txt",
      mime:"text/plain",bytes:"7",width:null,height:null,durationSeconds:null,hasSpoiler:false}};
  if (cursor === null && pinnedAttachments.has(thread.accountId)) {
    message.attachment=structuredClone(pinnedAttachments.get(thread.accountId)!);
    message.mediaKind=message.attachment.kind;
  }
  return {thread:structuredClone(thread),items:[message],nextCursor:cursor===null?next:null};
}
const client: CoreClient = {
  getAppPreferences:async()=>{
    const mode=preferenceReadMode;preferenceReadMode="normal";const view=structuredClone(appPreferences);
    if(mode==="hold")await new Promise<void>(resolve=>{releasePreferenceRead=resolve;});
    if(mode==="error")throw {code:"unavailable"};
    if(mode==="corrupt")return {...view,preferences:{...view.preferences,css:"forbidden"}} as unknown as typeof view;
    return view;
  },
  saveAppPreferences:async params=>{
    preferencesCalls.push(structuredClone({method:"saveAppPreferences",params}));const mode=preferencesMode;preferencesMode="normal";
    if(mode==="hold")await new Promise<void>(resolve=>{releasePreferences=resolve;});
    if(mode==="conflict"){appPreferences={revision:String(BigInt(appPreferences.revision)+1n),preferences:{...appPreferences.preferences,accent:"#aabbcc"}};publishPreferences();throw {code:"conflict"};}
    if(params.expectedRevision!==appPreferences.revision)throw {code:"conflict"};
    appPreferences={revision:String(BigInt(appPreferences.revision)+1n),preferences:structuredClone(params.preferences)};publishPreferences();
    if(mode==="lost")throw {code:"unavailable"};return structuredClone(appPreferences);
  },
  listChatTopics:async params=>{
    topicCalls.push(structuredClone({method:"listChatTopics",params}));
    if(!forums.has(params.thread.accountId)||params.thread.topicId!==null)throw {code:"unsupported"};
    const mode=nextTopics;nextTopics="normal";
    const index=params.cursor===null?0:JSON.parse(params.cursor)[2];
    if(params.cursor!==null&&params.cursor!==JSON.stringify([params.thread,params.source,index]))throw {code:"invalid_request"};
    const rows=params.source==="cache"?topicCache.get(params.thread.accountId)!:[topic(params.thread.accountId,"forum-remote",params.thread.accountId+" Remote <topic>")];
    const items=rows.slice(index,index+1),nextCursor=index+1<rows.length?JSON.stringify([params.thread,params.source,index+1]):null;
    const result:TopicPage={thread:structuredClone(params.thread),source:params.source,items:structuredClone(items),nextCursor};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseTopics=resolve;});
    if(mode==="error")throw {code:"unavailable",message:"sensitive topic fixture"};
    if(mode==="foreign")return {...result,source:params.source==="cache"?"remote":"cache"};
    if(mode==="empty")return {...result,items:[],nextCursor:null};
    if(params.source==="remote"){
      const cached=topicCache.get(params.thread.accountId)!;
      for(const item of items)if(!cached.some(row=>row.thread.topicId===item.thread.topicId))cached.push(structuredClone(item));
      publishTopics(params.thread.accountId); // Actual commit notification precedes remote response.
    }
    return result;
  },
  getChatTopic:async params=>{
    getTopicCalls.push(structuredClone({method:"getChatTopic",params}));
    const mode=nextTopicGet;nextTopicGet="normal";
    const result=topicCache.get(params.thread.accountId)?.find(row=>row.thread.topicId===params.thread.topicId);
    if(mode==="hold")await new Promise<void>(resolve=>{releaseTopicGet=resolve;});
    if(mode==="error")throw {code:"unavailable"};
    if(!forums.has(params.thread.accountId))throw {code:"unsupported"};if(!result)throw {code:"not_found"};
    return structuredClone(result);
  },
  listChatMembers: async params=>{
    memberCalls.push(structuredClone({method:"listChatMembers",params}));
    if(params.thread.topicId!==null)throw {code:"invalid_request"};
    const mode=nextMembers;nextMembers="normal";
    const index=params.cursor===null?0:Number(params.cursor);
    const item:MemberPreview={userId:params.thread.accountId+"-private-member-"+index,role:index===0?"admin":"member",
      displayName:index===0?params.thread.accountId+" <member> 😀":null,firstName:null,lastName:null,username:index===0?"<literal_username>":null,
      isBot:index===0?false:null,isContact:null,rank:index===0?"<script>literal rank</script>":null,joinedAt:index===0?"0":null};
    const result:MemberPage={thread:structuredClone(params.thread),filter:params.filter,items:[item],
      nextCursor:index===0||mode==="many"?String(index+1):null,total:"18446744073709551615"};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseMembers=resolve;});
    if(mode==="error")throw {code:"unsupported",message:"sensitive members fixture"};
    if(mode==="foreign")return {...result,filter:params.filter==="all"?"admins":"all"};
    if(mode==="empty")return {...result,items:[],nextCursor:null,total:null};
    if(mode==="short")return {...result,items:[]};
    return result;
  },
  searchMedia: async params => {
    mediaCalls.push(structuredClone({method:"searchMedia",params}));
    const mode=nextMedia;nextMedia="normal";
    const cursor=JSON.stringify([params.thread,params.kind,params.query,"next"]);
    if(params.cursor!==null&&params.cursor!==cursor)throw {code:"invalid_request"};
    const result:MediaSearchPage={thread:structuredClone(params.thread),kind:params.kind,query:params.query,
      items:[{messageId:params.thread.accountId+(params.cursor===null?"-media-first":"-media-last"),topicId:params.thread.topicId,
        direction:"in",sentAt:"0",senderName:"Media sender",text:params.thread.accountId+" shared <script> & literal 😀"+(params.query??""),entities:[],
        mediaKind:params.kind==="link"?null:"document",attachment:params.kind==="link"?null:{kind:"document",name:"secret <media>.txt",
          mime:"text/plain",bytes:"18446744073709551615",width:null,height:null,durationSeconds:null,hasSpoiler:true}}],
      nextCursor:params.cursor===null?cursor:null};
    if(mediaTextVariant!=="plain") {
      const message=result.items[0];
      message.text="secret caption <script> 😀"+(mediaTextVariant==="text"?" changed body":"");
      message.entities=[{type:"spoiler",offset:0,length:6}];
      if(mediaTextVariant==="entities")message.entities.push({type:"bold",offset:7,length:7});
    }
    if(mode==="hold")await new Promise<void>(resolve=>{releaseMedia=resolve;});
    if(mode==="error")throw {code:"unavailable",message:"sensitive media fixture"};
    if(mode==="foreign")return {...result,query:"foreign"};
    if(mode==="empty")return {...result,items:[],nextCursor:null};
    if(mode==="short")return {...result,items:[]};
    return result;
  },
  getOwnProfile: params => profileRead({method:"getOwnProfile",params}, params.accountId, "owner"),
  getSenderProfile: params => {
    const message = records.get(params.thread.accountId)?.find(row => row.rowKey === params.selection.rowKey
      && row.messageId === params.selection.messageId);
    if (!message || message.deleted || message.messageId.startsWith("local:")
      || params.selection.ownerContext.accountId !== params.thread.accountId
      || params.selection.ownerContext.sessionId !== "a".repeat(32)
      || params.selection.ownerContext.contextToken !== (params.thread.accountId === "Alpha" ? "b" : "c").repeat(32)) throw {code:"conflict"};
    return profileRead({method:"getSenderProfile",params}, params.thread.accountId, "sender");
  },
  listPinnedMessages: async params => {
    pinnedCalls.push(structuredClone({method:"listPinnedMessages",params}));
    const mode=nextPinned;nextPinned="normal";
    const page=pinnedPage(params.thread,params.cursor);
    if(mode==="hold")await new Promise<void>(resolve=>{releasePinned=resolve;});
    if(mode==="error")throw {code:"unavailable",message:"sensitive pinned fixture"};
    if(mode==="foreign")return {...page,thread:{...page.thread,accountId:"foreign"}};
    if(mode==="empty")return {...page,items:[],nextCursor:null};
    return page;
  },
  startFileSelection: async () => { throw { code: "unsupported" }; },
  listFileStages: async ({thread}) => {
    const stage:FileStage={stageId:(thread.topicId===null?"1":thread.topicId==="forum-open"?"2":"3").repeat(32),sessionId:"0".repeat(32),requestKey:null,
      thread:structuredClone(thread),state:"ready",name:"Prepared draft file.txt",bytes:"12",format:"other",copiedBytes:"12",outboxId:null,outboxRow:null,error:null};
    return {sessionId:"0".repeat(32),items:forums.has(thread.accountId)?[stage]:[],nextCursor:null,remainingRequestKeys:4096};
  },
  cancelFileSelection: async () => { throw { code: "unsupported" }; },
  enqueueFile: async () => { throw { code: "unsupported" }; },
  refreshChatFlags: unused, setChatFlag: unused,
  refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  startMediaDownload: unused, startMediaSave: unused, cancelMediaJob: unused,
  listMediaJobs: async () => ({ sessionId: "fixture-session", jobs: [], nextCursor: null, remainingRequestKeys: 4096 }),
  votePoll: unused, closePoll: unused, refreshPoll: unused,
  subscribe: async listener => {
    const mode=subscriptionMode;
    if(mode === "hold") await new Promise<void>((resolve,reject)=>{heldSubscriptions.push({resolve,reject});});
    if(mode === "error") throw Error("sensitive subscription fixture");
    listeners.add(listener); return () => { listeners.delete(listener); };
  },
  inventory: async () => structuredClone({ composerAccess: { chooseFile: false }, mediaAccess: { saveCopy: false }, plugins: [plugin], accounts:accountsVisible?accounts:[] }),
  listChats: async ({ accountId }) => [chat(accountId)],
  history: async ({ thread }) => {
    if (!historyAvailable) throw { code: "unavailable" };
    if(forums.has(thread.accountId)) {
      topicHistoryCalls.push(structuredClone(thread));
      if(thread.topicId!==null&&!topicCache.get(thread.accountId)?.some(row=>row.thread.topicId===thread.topicId))throw {code:"not_found"};
    }
    const rows=forums.has(thread.accountId)&&thread.topicId!==null?records.get(thread.accountId)!.filter(row=>row.topicId===thread.topicId):records.get(thread.accountId)!;
    return { items: structuredClone(rows).map(message => ({ kind: "message" as const, message })), moreOlder: false, moreNewer: false,
      ownerContext: {accountId:thread.accountId,sessionId:"a".repeat(32),contextToken:(thread.accountId==="Alpha"?"b":"c").repeat(32)} };
  },
  listOutbox: async () => [],
  editText: params => mutate({ method: "editText", params }, () => {
    const message = target(params.thread, params.messageId); message.text = params.text; message.entities = params.entities; message.edited = true;
  }),
  deleteMessages: params => mutate({ method: "deleteMessages", params }, () => {
    params.messageIds.forEach(id => target(params.thread, id));
    records.set(params.thread.accountId, records.get(params.thread.accountId)!.filter(row => !params.messageIds.includes(row.messageId)));
  }),
  pinMessage: params => mutate({ method: "pinMessage", params }, () => { target(params.thread, params.messageId).isPinned = true; }),
  unpinMessage: params => mutate({ method: "unpinMessage", params }, () => { target(params.thread, params.messageId).isPinned = false; }),
  enqueueText: async params => {
    sends.push(structuredClone({method:"enqueueText",params}));
    const mode=next;next="normal";
    if(mode==="hold")await new Promise<void>(resolve=>{release=resolve;});
    const rows=records.get(params.thread.accountId)!;
    rows.push({rowKey:String(100+sends.length),messageId:"reply-"+sends.length,topicId:params.thread.topicId,
      direction:"out",sentAt:"3",senderName:null,text:params.text,entities:[],mediaKind:null,edited:false,deleted:false,delivery:"sent",
      replyTo:params.replyTo?{messageId:params.replyTo.messageId,chatId:null}:null});
    publish(params.thread.accountId);
    if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true};
    return {thread:params.thread,id:String(sends.length),kind:"sendText",state:"sent",doneBytes:null,totalBytes:null,
      outcomeUnknown:false,echoRowKey:null,nextAttemptAt:null};
  },
  fillGap: unused, cancelOutbox: unused, retryOutbox: unused, search: unused, addAccount: unused,
  getSettings: unused, saveSettings: unused, getAuthStep: unused, beginAuth: unused, submitAuth: unused, cancelAuth: unused,
};
Object.assign(window, { actionFixture: {
  calls: () => calls, sends:()=>sends, next(mode: typeof next) { next = mode; }, release() { release?.(); release = undefined; },
  subscriptionMode(mode:typeof subscriptionMode) {subscriptionMode=mode;},
  pendingSubscriptions:()=>heldSubscriptions.length,
  releaseSubscriptions(reject=false) {
    subscriptionMode="normal";
    for(const held of heldSubscriptions.splice(0)) {if(reject)held.reject(Error("late sensitive subscription"));else held.resolve();}
  },
  contrastMessages(enabled:boolean){
    if(enabled&&contrastOriginal===null){
      contrastOriginal=structuredClone(records.get("Alpha")!);
      const text="Synthetic quoted source";
      records.set("Alpha",(["in","out"] as const).map((direction,index):Message=>({
        rowKey:String(801+index),messageId:"contrast-"+direction,topicId:null,direction,senderName:"Synthetic sender",sentAt:String(index),text,
        entities:[{type:"blockquote",offset:0,length:text.length,collapsed:true}],mediaKind:"document",
        attachment:{kind:"document",name:"private synthetic filename",mime:"text/plain",bytes:"7",width:null,height:null,durationSeconds:null,hasSpoiler:true},
        edited:false,deleted:false,delivery:direction==="out"?"sent":null,replyTo:null,
      })));
    }else if(!enabled&&contrastOriginal!==null){records.set("Alpha",contrastOriginal);contrastOriginal=null;}
    publish("Alpha");
  },
  preferencesCalls:()=>preferencesCalls,preferences:()=>appPreferences,
  preferencesMode(mode:typeof preferencesMode){preferencesMode=mode;},releasePreferences(){releasePreferences?.();releasePreferences=undefined;},
  preferenceReadMode(mode:typeof preferenceReadMode){preferenceReadMode=mode;},releasePreferenceRead(){releasePreferenceRead?.();releasePreferenceRead=undefined;},
  externalPreferences(change:Partial<AppPreferences>){appPreferences={revision:String(BigInt(appPreferences.revision)+1n),preferences:{...appPreferences.preferences,...change}};publishPreferences();},
  accountsVisible(value:boolean){accountsVisible=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
  topicCalls:()=>topicCalls,getTopicCalls:()=>getTopicCalls,topicHistoryCalls:()=>topicHistoryCalls,
  nextTopics(mode:typeof nextTopics){nextTopics=mode;},releaseTopics(){releaseTopics?.();releaseTopics=undefined;},
  nextTopicGet(mode:typeof nextTopicGet){nextTopicGet=mode;},releaseTopicGet(){releaseTopicGet?.();releaseTopicGet=undefined;},
  enableForum(accountId:string){
    forums.add(accountId);chatScopes.set(accountId,{kind:"group",topicId:null});
    topicCache.set(accountId,[topic(accountId,"forum-open",accountId+" Open <topic>"),topic(accountId,"forum-closed",accountId+" Closed <topic>",true)]);
    for(const [index,id] of ["forum-open","forum-closed","forum-remote"].entries())records.get(accountId)!.push({rowKey:String(401+index),messageId:"topic-message-"+index,
      topicId:id,direction:"in",senderName:"Topic sender",sentAt:"4",text:accountId+" real topic message "+index,entities:[],mediaKind:null,edited:false,deleted:false,delivery:null,replyTo:null});
    publish(accountId);
  },
  changeTopic(accountId:string,id:string,title:string,closed=false){const row=topicCache.get(accountId)!.find(item=>item.thread.topicId===id)!;row.title=title;row.closed=closed;publishTopics(accountId);},
  removeTopic(accountId:string,id:string){topicCache.set(accountId,topicCache.get(accountId)!.filter(row=>row.thread.topicId!==id));publishTopics(accountId);},
  refreshParent(accountId:string){publish(accountId);},
  parentPosting(accountId:string,value:boolean|null){forumPosting.set(accountId,value);publish(accountId);},
  memberCalls:()=>memberCalls,nextMembers(mode:typeof nextMembers){nextMembers=mode;},
  releaseMembers(){releaseMembers?.();releaseMembers=undefined;},
  chatScope(accountId:string,kind:string,topicId:string|null){chatScopes.set(accountId,{kind,topicId});publish(accountId);},
  mediaCalls:()=>mediaCalls,nextMedia(mode:typeof nextMedia){nextMedia=mode;},
  releaseMedia(){releaseMedia?.();releaseMedia=undefined;},
  mediaCaption(variant:typeof mediaTextVariant){mediaTextVariant=variant;},
  mediaCapability(value:boolean|{kinds?:(string|number|null)[]|null}){plugin.capabilities!["media.search"]=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
  profileCalls:()=>profileCalls, nextProfile(mode:typeof nextProfile) {nextProfile=mode;},
  releaseProfile() {releaseProfile?.();releaseProfile=undefined;},
  invalidateSender(accountId:string) {
    const message=records.get(accountId)!.find(row=>row.messageId==="outgoing")!;
    message.deleted=true; publish(accountId);
  },
  pinnedCalls:()=>pinnedCalls, nextPinned(mode:typeof nextPinned) {nextPinned=mode;},
  pinnedAttachment(accountId:string,name:string,hasSpoiler:boolean,bytes="7") {
    pinnedAttachments.set(accountId,{kind:"document",name,mime:"text/plain",bytes,width:null,height:null,
      durationSeconds:null,hasSpoiler});
  },
  releasePinned() {releasePinned?.();releasePinned=undefined;},
  accountPhase(accountId:string,phase:"running"|"stopped") {
    const account=accounts.find(item=>item.accountId===accountId)!;
    account.phase=phase;account.state=phase==="running"?"connected":"disconnected";
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  historyAvailable(value: boolean) { historyAvailable = value; },
  capability(key: string, value: boolean) { plugin.capabilities![key] = value; listeners.forEach(listener => listener({ kind: "inventory" })); },
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
