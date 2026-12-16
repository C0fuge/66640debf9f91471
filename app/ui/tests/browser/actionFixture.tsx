import { notificationExceptionsFixture } from "./notificationExceptionsFixture";
import { accountSignOutFixture } from "./accountSignOutFixture";
import { savedGifsFixture } from "./savedGifsFixture";
import { folderRulesFixture } from "./folderRulesFixture";
import { pinnedOrderFixture } from "./pinnedOrderFixture";
import { chatLeaveFixture } from "./chatLeaveFixture";
import { ownProfileFixture } from "./ownProfileFixture";
import { clearHistoryResetFixture } from "./clearHistoryResetFixture";
import { clearHistoryFixture } from "./clearHistoryFixture";
import { groupJoinFixture } from "./groupJoinFixture";
import { groupCreateFixture } from "./groupCreateFixture";
import { groupPhotoUploadFixture } from "./groupPhotoUploadFixture";
import { groupPhotoFixture } from "./groupPhotoFixture";
import { groupJoinRequestsFixture } from "./groupJoinRequestsFixture";
import { groupActionLedger } from "../../src/components/groups/groupActionLedger";
import { emptyAdminRights } from "../../src/core/groupMemberAdmin";
import { groupMemberAdminFixture } from "./groupMemberAdminFixture";
import { groupMemberBanFixture } from "./groupMemberBanFixture";
import { groupMemberInviteFixture } from "./groupMemberInviteFixture";
import { groupPermissionsFixture } from "./groupPermissionsFixture";
import { groupInviteLinkFixture } from "./groupInviteLinkFixture";
import { groupSlowModeFixture } from "./groupSlowModeFixture";
import { groupMetadataFixture } from "./groupMetadataFixture";
import { manualFolderFixture } from "./manualFolderFixture";
import { scheduledFixture } from "./scheduledFixture";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import { cachedMediaFingerprint } from "../../src/components/thread/cachedMedia";
import { stickerSends } from "../../src/components/composer/stickerSends";
import { draftFor, replySelection } from "../../src/components/composer/drafts";
import { binaryMediaSource,blobMediaSource,disposeMediaResource,validMediaResource } from "../../src/core/mediaSource";
import type { AccountSummary, Attachment, ChatSummary, CoreChange, CoreClient, CoreRequest, FileStage, MediaJob, MediaSearchPage, MemberPage, MemberPreview, Message, PinnedPage, PinnedPreview, PluginSummary, ProfileSummary, ProfileView, ReplySelection, ThreadKey, TopicPage, TopicSummary, AppPreferences, SearchPage, HistoryPage, OutboxItem,BlockedUsersPage,BlockedUserSummary,CommonChatsView,CachedMediaDescriptor,LookupContact,LookupView,AccountSessionsView,SessionSummary,BotCommandsView,MessageRepliesView } from "../../src/core";
import "../../src/styles.css";
import type { MessageReadersView,MessageTranslationView } from "../../src/core";
import type { InstalledStickerPacks,StickerPackSummary,StickerPackChoices,StickerPackSearch,PastStickerReceipt,PastStickerReceiptPage,StickerSendIntent,StickerSendReceipt,StickerSendTarget,FolderCacheView,FolderChatsView,FolderSummary,StickerChoice,StickerChoicesView,StickerSource } from "../../src/core";

const plugin: PluginSummary = { pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running", authMethods: [], settingsSchema: null,
  capabilities: { edit: true, "send.entities": true, delete: true, "delete.for_me": false, pin: true, unpin: true } };
const accounts: AccountSummary[] = ["Alpha", "Beta"].map(accountId => ({ accountId, label: accountId, pluginId: "fixture", enabled: true, phase: "running" as const, state: "connected", reconnecting: false }));
const listeners = new Set<(event: CoreChange) => void>();
const notificationExceptions = notificationExceptionsFixture(change => listeners.forEach(listener => listener(change)));
let subscriptionMode: "normal" | "hold" | "error" = "normal";
const heldSubscriptions: {resolve:()=>void;reject:(cause:unknown)=>void}[] = [];
const pinnedOrder=pinnedOrderFixture(plugin,listeners);
const folderRules=folderRulesFixture(plugin,listeners);
const accountSignOut=accountSignOutFixture(plugin,accounts,listeners);
const savedGifs=savedGifsFixture(plugin,accounts,listeners);
const scheduled = scheduledFixture(plugin, listeners);
const manualFolders = manualFolderFixture(plugin,listeners);
const groupMetadata = groupMetadataFixture(plugin,listeners);
const groupJoinRequests=groupJoinRequestsFixture(plugin,listeners);
const groupMemberAdmin = groupMemberAdminFixture(plugin,listeners);
const groupMemberBan = groupMemberBanFixture(plugin,listeners);
const groupMemberInvite = groupMemberInviteFixture(plugin,listeners);
const groupPermissions = groupPermissionsFixture(plugin,listeners);
const groupInviteLink = groupInviteLinkFixture(plugin,listeners);
const creation=groupCreateFixture(plugin,listeners);
const joining=groupJoinFixture(plugin,listeners);
const historyClear=clearHistoryFixture(plugin,listeners);
const leaving=chatLeaveFixture(plugin,listeners);
const groupPhoto=groupPhotoFixture(plugin,listeners);
const photoUpload=groupPhotoUploadFixture(plugin,listeners);
const groupSlowMode = groupSlowModeFixture(plugin,listeners);
let pinnedIsolationInventoryReads=0,pinnedIsolationChatReads=0;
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
let topicManagementEnabled=false,topicProofsEnabled=true,topicProofCounter=0,createdTopicId=100;
const topicManagementCalls:CoreRequest[]=[];
let nextTopicMutation:"normal"|"hold"|"unknown"|"reject"|"foreign"|"wrongColor"="normal",releaseTopicMutation:(()=>void)|undefined;
const topicMutationBusy=new Set<string>(),topicRunEpoch=new Map<string,number>();
interface TopicProof {parent:ThreadKey;epoch:number;issued:Map<string,TopicSummary>}
const topicProofs=new Map<string,TopicProof>();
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
let clearOriginalScope:{kind:string;topicId:string|null}|undefined,clearOriginalForum=false;
const chatScopes=new Map<string,{kind:string;topicId:string|null}>();
let leaveOriginalScope:{kind:string;topicId:string|null}|undefined,leaveOriginalForum=false,leaveTargetEnabled=false;
const mediaCalls: CoreRequest[] = [];
let nextMedia: "normal" | "hold" | "error" | "foreign" | "empty" | "short" = "normal";
let releaseMedia:(()=>void)|undefined;
let mediaTextVariant: "plain" | "spoiler" | "entities" | "text" = "plain";
let ownProfileEnabled=false;
let profilePhotosEnabled=false,profilePhotoLongLabel=false,photoProofSerial=0,originalProfilePhotoCapability:NonNullable<PluginSummary["capabilities"]>[string]|undefined;
let nextProfilePhoto:"normal"|"empty"|"hold"|"unsupported"|"malformed"|"foreign"|"wrongUser"|"decode"="normal",releaseProfilePhoto:(()=>void)|undefined;
const profilePhotoProofs=new Map<string,{accountId:string;userId:string}>(),profilePhotoCalls:CoreRequest[]=[];
const ownProfile=ownProfileFixture(plugin,listeners,(accountId,userId)=>{for(const [token,source] of profilePhotoProofs)if(source.accountId===accountId&&source.userId===userId)profilePhotoProofs.delete(token);});
function issueProfilePhoto(accountId:string,userId:string){if(!profilePhotosEnabled||plugin.capabilities?.["profile.photos"]!==true)return null;
  const context=(0x700000+(++photoProofSerial)).toString(16).padStart(32,"0");profilePhotoProofs.set(context,{accountId,userId});return context;}
const profileCalls: CoreRequest[] = [];
let userControlsEnabled=false,userContextCounter=0,controlsProfileMode:"normal"|"unknown"|"self"|"noIdentity"|"legacy"="normal";
type ControlCapability=NonNullable<PluginSummary["capabilities"]>[string]|undefined;
let originalUserCapabilities:Record<string,ControlCapability>|null=null;
interface UserContext {accountId:string;generation:number;users:Map<string,boolean|null>;source:"profile"|"list";next:number;consumed:boolean;cursorConsumed:boolean;writable:boolean}
const userContexts=new Map<string,UserContext>(),userGenerations=new Map<string,number>(),blockedState=new Map<string,boolean>();
const userControlCalls:CoreRequest[]=[],commonCalls:CoreRequest[]=[],blockedCalls:CoreRequest[]=[];
let nextUserWrite:"normal"|"hold"|"unknown"|"refused"|"malformed"="normal",releaseUserWrite:(()=>void)|undefined;
let nextCommon:"normal"|"hold"|"empty"|"foreign"|"error"="normal",releaseCommon:(()=>void)|undefined;
let nextBlocked:"normal"|"hold"|"empty"|"short"|"many"|"readonly"|"foreign"|"error"|"self"="normal",releaseBlocked:(()=>void)|undefined;
const userKey=(accountId:string,userId:string)=>JSON.stringify([accountId,userId]);
function userContext(accountId:string,users:Map<string,boolean|null>,source:"profile"|"list",next=32,writable=true){
  const token="user-context-"+(++userContextCounter);userContexts.set(token,{accountId,generation:userGenerations.get(accountId)??0,users,source,next,consumed:false,cursorConsumed:false,writable});return token;
}
function controlContext(accountId:string,token:string){const value=userContexts.get(token);
  if(!value||value.accountId!==accountId||value.generation!==(userGenerations.get(accountId)??0))throw {code:"conflict"};return value;}
let contactManagementEnabled=false,contactSerial=0,originalContactCapabilities:Record<string,ControlCapability>|null=null,originalContactUserControls=false;
const contactContexts=new Map<string,{accountId:string;userId:string;generation:number;member:boolean;used:boolean}>(),contactState=new Map<string,LookupContact>();
const lookupCalls:{method:"lookupUsername"|"lookupPhone";accountId:string}[]=[],contactCalls:CoreRequest[]=[];
let nextLookup:"normal"|"hold"|"foreign"|"dual"|"empty"|"group"|"self"|"unknown"|"hidden"|"deleted"|"error"="normal",releaseLookup:(()=>void)|undefined;
let nextContactWrite:"normal"|"hold"|"unknown"|"refused"|"malformed"="normal",releaseContactWrite:(()=>void)|undefined;
const phoneDeadlines=new Map<string,number>();
let discoveryEnabled=false,discoveryCounter=0,originalDiscoveryCapabilities:Record<string,ControlCapability>|null=null;
const botReadProofs=new Map<string,{accountId:string;generation:number}>(),replyReadProofs=new Map<string,{thread:ThreadKey;selection:string;peer:string;offset:number;generation:number}>();
const botCommandCalls:CoreRequest[]=[],messageReplyCalls:CoreRequest[]=[];
let nextCommandRead:"normal"|"empty"|"hold"|"foreign"|"scope"|"malformed"|"nonbot"="normal",releaseCommandRead:(()=>void)|undefined;
let nextReplyRead:"normal"|"short"|"empty"|"hold"|"many"|"foreign"|"peer"|"duplicate"|"cycle"|"child"|"spoiler"="normal",releaseReplyRead:(()=>void)|undefined;
let botLookupMode:"normal"|"unknown"|"nonbot"|"legacy"|"self"|"deleted"="normal";
let messageExtrasEnabled=false,originalExtrasCapabilities:Record<string,ControlCapability>|null=null;
type ExtrasMode="normal"|"empty"|"plain"|"many"|"hold"|"foreign"|"duplicate"|"malformed"|"split"|"zero"|"crossing"|"deep"|"error"|"sourceTag";
let nextReaderRead:ExtrasMode="normal",nextTranslationRead:ExtrasMode="normal",releaseReaderRead:(()=>void)|undefined,releaseTranslationRead:(()=>void)|undefined;
const messageReaderCalls:CoreRequest[]=[],translationCalls:CoreRequest[]=[],extraChangedRows=new Map<string,Message>();
let stickerChoicesEnabled=false,originalStickerCapabilities:Record<string,ControlCapability>|null=null,stickerSerial=0;
type StickerListMode="normal"|"empty"|"many"|"max"|"readonly"|"noPreview"|"noSend"|"hold"|"duplicate"|"foreign"|"malformed"|"path"|"long"|"error";
let nextStickerList:StickerListMode="normal",releaseStickerList:(()=>void)|undefined,nextStickerWrite:"normal"|"hold"|"unknown"|"refused"|"malformed"="normal",releaseStickerWrite:(()=>void)|undefined;
const stickerListCalls:CoreRequest[]=[],stickerFavoriteCalls:CoreRequest[]=[],stickerEpochs=new Map<string,number>(),stickerWriting=new Set<string>();
let stickerSendingEnabled=false,originalStickerSendCapability:ControlCapability,stickerSendSerial=0;
let nextStickerSend:"normal"|"hold"|"lost"|"unknown"|"refused"|"malformed"|"busy"="normal",releaseStickerSend:(()=>void)|undefined;
let nextStickerReceipt:"normal"|"sent"|"missing"|"hold"|"malformed"="normal",releaseStickerReceipt:(()=>void)|undefined;
const stickerSendCalls:CoreRequest[]=[],stickerReceiptCalls:CoreRequest[]=[];let stickerFrames=0;
const stickerMessageIds=new Set<string>();let restoreStickerReply:(()=>void)|null=null;
const stickerSendProofs=new Map<string,{accountId:string;target:StickerSendTarget;generation:number;rows:Map<string,string>;used:boolean}>();
const stickerJournal=new Map<string,{intent:StickerSendIntent;receipt:StickerSendReceipt}>();
const sendIdentity=(value:StickerSendIntent)=>JSON.stringify([value.thread.accountId,value.thread.chatId,value.thread.topicId,value.stickerId,value.sendContext,value.requestKey,value.replyTo]);
const sendKey=(value:StickerSendIntent)=>JSON.stringify([value.thread.accountId,value.requestKey]);
function unknownStickerReceipt(requestKey:string):StickerSendReceipt{return {requestKey,status:"unknown",sendId:null,messageId:null,errorCode:"outcomeUnknown"};}
function checkSendTarget(accountId:string,target:StickerSendTarget){
  if(!target||target.thread.accountId!==accountId||target.thread.chatId!=="chat"||!Object.hasOwn(target,"replyTo"))throw {code:"invalid_request"};
  if(target.thread.topicId!==null&&!topicCache.get(accountId)?.some(topic=>topic.thread.topicId===target.thread.topicId&&!topic.closed))throw {code:"conflict"};
  if(target.replyTo!==null){const row=cachedRows(target.thread).find(row=>row.messageId===target.replyTo!.messageId&&row.rowKey===target.replyTo!.rowKey);
    if(!row||row.topicId!==target.thread.topicId||row.deleted||JSON.stringify(target.replyTo.ownerContext)!==JSON.stringify(historyOwner(accountId)))throw {code:"conflict"};}
}
let packSearchEnabled=false,originalSearchCapability:ControlCapability,nextPackSearch:"normal"|"hold"|"empty"|"echo"|"malformed"|"readonly"|"error"="normal",releasePackSearch:(()=>void)|undefined;
const packSearchCalls:CoreRequest[]=[];
let associatedPackTitle="Associated <ordinary pack>";
let packManagementEnabled=false,originalManageCapability:ControlCapability,managementSerial=0;
let nextAssociated:"normal"|"hold"|"unknown"|"readonly"|"malformed"="normal",releaseAssociated:(()=>void)|undefined;
let nextPackManagement:"normal"|"archive"|"hold"|"unknown"|"refused"|"malformed"="normal",releasePackManagement:(()=>void)|undefined;
const associatedPackCalls:CoreRequest[]=[],packManagementCalls:CoreRequest[]=[];let associatedNativeReads=0,packWritesWithAttachedImage=0;
const associatedContexts=new Map<string,{accountId:string;generation:number;rows:Map<string,string|null>}>();
const packLogicalOrigins=new Map<string,string>();
const managementContexts=new Map<string,{accountId:string;packId:string;logical:string;generation:number;used:boolean}>(),packInstallation=new Map<string,boolean>();
const managedState=(accountId:string,logical:string,initial:boolean)=>packInstallation.get(JSON.stringify([accountId,logical]))??initial;
function managementProof(accountId:string,packId:string,logical:string,known:boolean){if(!packManagementEnabled||!known||!plugin.capabilities?.["stickers.manage"])return null;
  const token="pack-management-"+(++managementSerial);managementContexts.set(token,{accountId,packId,logical,generation:stickerEpochs.get(accountId)??0,used:false});return token;}
// Distinct actual issued pack receipts/documents and cold saved journal rows.
let packsEnabled=false,packSerial=0,nextPackList:"normal"|"hold"|"readonly"|"malformed"="normal",releasePackList:(()=>void)|undefined;
let nextPackDetail:"normal"|"hold"|"malformed"|"nullProof"="normal",releasePackDetail:(()=>void)|undefined;
const installedPackCalls:CoreRequest[]=[],packDetailCalls:CoreRequest[]=[],pastStickerCalls:CoreRequest[]=[];
const packContexts=new Map<string,{accountId:string;generation:number;source?:"installed"|"search";query?:string;rows:Map<string,StickerPackSummary>}>();
let nextPastSticker:"normal"|"hold"|"malformed"|"foreign"="normal",releasePastSticker:(()=>void)|undefined,pastSerial=0,pastGeneration=0;
const pastCursors=new Map<string,{accountId:string;highWater:number;before:number;generation:number}>();
const coldStickerRows=new Map<string,PastStickerReceipt[]>();
function coldRows(accountId:string){let rows=coldStickerRows.get(accountId);if(!rows){rows=Array.from({length:70},(_,index):PastStickerReceipt=>({
  sendId:(0xf000+index).toString(16).padStart(32,"0"),thread:{accountId,chatId:"original-cold-destination",topicId:index===1?"old-topic":null},
  destinationTitle:index===1?null:"Cold saved <destination> "+index,status:index===0?"refused":index===1?"unknown":index===2?"sending":"sent",
  messageId:index>2?String(index):null,errorCode:index===0?"unsupported":index===1?"outcomeUnknown":null,
  createdAt:index===2?"-9223372036854775808":"0",updatedAt:String(-index),
}));coldStickerRows.set(accountId,rows);}return rows;}
let stickerPreviewsEnabled=false,nextThumbnail:"normal"|"hold"|"missing"|"error"|"kind"|"large"|"decode"="normal",releaseThumbnail:(()=>void)|undefined;
let nextThumbnailSource:"normal"|"hold"|"forged"="normal",releaseThumbnailSource:(()=>void)|undefined,thumbnailSourceCalls=0,thumbnailUnsafeRevocations=0,restoreThumbnailRevoke:(()=>void)|undefined;
const thumbnailInventories=new Set<PluginSummary>();let thumbnailWritesWithAttachedImage=0;
const thumbnailCalls:CoreRequest[]=[],thumbnailContexts=new Map<string,{accountId:string;source:StickerSource|"pack";generation:number;rows:Map<string,string>}>();
const thumbnailResources:{resource:unknown;descriptor:CachedMediaDescriptor}[]=[];
let stickerVideosEnabled=false,nextClip:"normal"|"hold"|"missing"|"error"|"kind"|"large"|"decode"="normal",releaseClip:(()=>void)|undefined;
const clipCalls:CoreRequest[]=[],clipContexts=new Map<string,{accountId:string;generation:number;rows:Set<string>}>();
function issueClip(accountId:string,items:StickerChoice[],prefix:string):string|null{
  const rows=new Set(items.filter(row=>row.format==="video").map(row=>row.stickerId));if(!stickerVideosEnabled||!rows.size)return null;
  const token=prefix+"-clip";clipContexts.set(token,{accountId,generation:stickerEpochs.get(accountId)??0,rows});return token;
}
const favoriteDocuments=new Map<string,Set<string>>(),stickerContexts=new Map<string,{accountId:string;source:StickerSource;generation:number;rows:Map<string,string>;used:boolean}>();
function favoritesFor(accountId:string){let rows=favoriteDocuments.get(accountId);if(!rows){rows=new Set(["shared-ordinary-document"]);favoriteDocuments.set(accountId,rows);}return rows;}
// Synthetic actual cached rows and definition/source membership snapshots. No
// remote data, category hydration or native folder behavior is claimed here.
let foldersEnabled=false,originalFolderCapabilities:Record<string,ControlCapability>|null=null,folderRevision=0,folderSerial=0;
let manualCachedTitle:string|null=null;
let folderDefault=true,folderExplicit=true,nextFolderMembers:"normal"|"hold"|"foreign"|"error"|"many"="normal";
let nextFolderRefresh:"normal"|"hold"|"error"|"remove"|"noDefault"="normal",releaseFolderMembers:(()=>void)|undefined,releaseFolderRefresh:(()=>void)|undefined;
const folderCacheCalls:CoreRequest[]=[],folderMemberCalls:CoreRequest[]=[],folderRefreshCalls:CoreRequest[]=[];
const folderContexts=new Map<string,{accountId:string;revision:number}>();
function folderDefinitions():FolderSummary[]{
  const row=(folderId:string,title:string,position:number,matching="telegram",kind="custom",isShared:boolean|null=false):FolderSummary=>
    ({folderId,title,emoticon:null,position:String(position),kind,matching,isShared});
  return [...(folderExplicit?[row("explicit",manualCachedTitle??"Literal <folder> & one",0)]:[]),...(folderDefault?[row("0","",1,"telegram","default")]:[]),
    row("dynamic","Partial <folder>",2),row("empty","Empty <folder>",3),row("generic","Generic <folder>",4,"generic"),
    row("unsupported","Generic dynamic <folder>",5,"generic"),row("future","Future <folder>",6,"future","future",null),row("main","Contains selected chat",7,"telegram","chatlist",null),...folderRules.candidates()];
}
function folderRows(accountId:string):ChatSummary[]{
  return [chat(accountId),...["pinned-known","archived-known","local-only-known","excluded-known"].map((chatId,index)=>
    ({...chat(accountId),thread:{accountId,chatId,topicId:null},title:["Pinned cached chat","Archived cached chat","Local-source cached chat","Excluded cached chat"][index],
      kind:"group",isForum:false,archived:chatId==="archived-known",pinned:chatId==="archived-known",lastMessageAt:String(30-index),lastMessagePreview:"Saved literal <preview>"}))];
}
function folderView(accountId:string,status:FolderCacheView["status"]):FolderCacheView{
  const context="folder-observation-"+(++folderSerial);folderContexts.set(context,{accountId,revision:folderRevision});
  return {accountId,context,status,items:folderDefinitions()};
}
function requireFolderContext(accountId:string,context:string){const actual=folderContexts.get(context);if(!foldersEnabled||!actual||actual.accountId!==accountId||actual.revision!==folderRevision)throw {code:"conflict"};}
function publishFolders(accountId:string){listeners.forEach(listener=>listener({kind:"folders",accountId}));}
let accountSessionsEnabled=false,originalSessionsCapability:ControlCapability,sessionCounter=0;
const sessionRows=new Map<string,SessionSummary[]>(),sessionEpochs=new Map<string,number>();
const sessionContexts=new Map<string,{accountId:string;epoch:number;ids:Map<string,boolean>;used:boolean}>(),sessionWrites=new Set<string>();
const sessionListCalls:CoreRequest[]=[],sessionTerminationCalls:CoreRequest[]=[];
let nextSessionList:"normal"|"hold"|"readonly"|"empty"|"noCurrent"|"twoCurrent"|"duplicate"|"missing"|"foreign"|"many"|"error"="normal",releaseSessionList:(()=>void)|undefined;
let nextSessionTermination:"normal"|"hold"|"unknown"|"refused"|"malformed"="normal",releaseSessionTermination:(()=>void)|undefined;
function sessionRow(accountId:string,sessionId="-9223372036854775808",current=false):SessionSummary{
  return {sessionId,current,device:accountId+(current?" current <device>":" native <device>"),platform:"Literal <native platform>",app:"Observed <app>",ip:current?null:"203.0.113.41",country:"",location:null,createdAt:"0",activeAt:null,official:current?true:null};
}
function storedSessions(accountId:string){let rows=sessionRows.get(accountId);if(!rows){rows=[sessionRow(accountId,"0",true),sessionRow(accountId)];sessionRows.set(accountId,rows);}return rows;}
function sessionContext(accountId:string,rows:SessionSummary[]){const token="sessions-context-"+(++sessionCounter);sessionContexts.set(token,{accountId,epoch:sessionEpochs.get(accountId)??0,ids:new Map(rows.map(row=>[row.sessionId,row.current])),used:false});return token;}
function observedContact(accountId:string,userId="resolved-private-id"):LookupContact{
  return structuredClone(contactState.get(userKey(accountId,userId))??{userId,displayName:accountId+" native <contact>",firstName:"Observed",lastName:"",username:"primary_alias",phone:null,
    isContact:userId==="sender-private-id",isBot:null,isDeleted:false,isVerified:null,isPremium:null});
}
function contactContext(accountId:string,user:LookupContact){
  if(user.isContact===null||user.isDeleted===true||user.userId==="owner-private-id")return null;
  const token="contact-context-"+(++contactSerial);contactContexts.set(token,{accountId,userId:user.userId,generation:userGenerations.get(accountId)??0,member:user.isContact,used:false});return token;
}
async function lookupContact(accountId:string,byPhone:boolean):Promise<LookupView>{
  if(!contactManagementEnabled&&!discoveryEnabled)throw {code:"unsupported"};
  if(byPhone){if((phoneDeadlines.get(accountId)??0)>performance.now())throw {code:"unavailable"};phoneDeadlines.set(accountId,performance.now()+3000);}
  // Deliberately do not retain the submitted phone/query even in the fixture log.
  lookupCalls.push({method:byPhone?"lookupPhone":"lookupUsername",accountId});const mode=nextLookup;nextLookup="normal";
  const user=observedContact(accountId);if(mode==="self")user.userId="owner-private-id";if(mode==="unknown")user.isContact=null;if(mode==="deleted")user.isDeleted=true;if(mode==="hidden")user.phone=null;
  if(profilePhotosEnabled){user.userId="102";user.isBot=false;if(profilePhotoLongLabel)user.displayName="Literal <person> & "+"длинное имя ".repeat(18);}
  const value:LookupView={photoContext:null,accountId,contact:user,conversation:null,contactContext:contactContext(accountId,user)};
  if(discoveryEnabled){user.isContact=null;user.isBot=botLookupMode==="unknown"?null:botLookupMode!=="nonbot";user.isDeleted=botLookupMode==="deleted";value.contactContext=null;
    if(botLookupMode==="self")user.userId="owner-private-id";
    if(botLookupMode!=="legacy"){value.botContext=null;if(user.isBot===true&&!user.isDeleted&&botLookupMode!=="self"){
      const proof="bot-read-proof-"+(++discoveryCounter);botReadProofs.set(proof,{accountId,generation:userGenerations.get(accountId)??0});value.botContext=proof;}}
  }
  if(mode==="empty")Object.assign(value,{contact:null,contactContext:null});
  if(mode==="group"||mode==="dual"){value.conversation={chatId:"uncached-native-group",kind:"group",title:"Literal <native group>",username:"group_primary",isForum:null};if(mode==="group"){value.contact=null;value.contactContext=null;}}
  if(value.contact&&value.contact.isBot===false&&value.contact.isDeleted===false)value.photoContext=issueProfilePhoto(accountId,value.contact.userId);
  if(mode==="hold")await new Promise<void>(resolve=>{releaseLookup=resolve;});if(mode==="error")throw {code:"unsupported",message:"private query should not leak"};if(mode==="foreign")value.accountId="foreign";return value;
}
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
  if(contactManagementEnabled&&kind==="sender"){const contact=observedContact(accountId,profile.userId);Object.assign(profile,{displayName:contact.displayName??"",firstName:contact.firstName,lastName:contact.lastName,phone:contact.phone,isContact:contact.isContact});}
  if(ownProfileEnabled&&kind==="owner")profile.userId="100";
  if(profilePhotosEnabled){profile.userId=kind==="owner"?"100":"101";if(profilePhotoLongLabel)profile.displayName="Literal <person> & "+"длинное имя ".repeat(18);}
  const result:ProfileView={photoContext:issueProfilePhoto(accountId,profile.userId),accountId:mode === "foreign" ? "foreign" : accountId,profile};
  if(contactManagementEnabled&&kind==="sender")result.contactContext=contactContext(accountId,observedContact(accountId,profile.userId));
  if(userControlsEnabled){
    profile.isBlocked=blockedState.get(userKey(accountId,profile.userId))??false;
    if(controlsProfileMode==="unknown")profile.isBlocked=null;
    if(controlsProfileMode==="self")profile.userId="owner-private-id";
    if(kind==="sender"&&controlsProfileMode!=="legacy")result.userContext=controlsProfileMode==="self"||controlsProfileMode==="noIdentity"?null:
      userContext(accountId,new Map([[profile.userId,profile.isBlocked]]),"profile");
  }
  return result;
}
const pinnedAttachments = new Map<string, Attachment>();
let nextPinned: "normal" | "hold" | "error" | "foreign" | "empty" = "normal";
let releasePinned: (() => void) | undefined;
let next: "normal" | "unknown" | "hold" = "normal";
let release: (() => void) | undefined;
let historyAvailable = true;
let crowdedOutbox: OutboxItem[] = [], restoreCrowdedComposer: (() => void) | null = null;
const cachedSearchCalls:CoreRequest[]=[],cachedOpenCalls:CoreRequest[]=[],cachedHistoryCalls:CoreRequest[]=[];
let cachedSearchEnabled=false,searchCounter=0;
let nextCachedSearch:"normal"|"hold"|"error"|"foreign"|"malformed"|"missingContext"="normal",releaseCachedSearch:(()=>void)|undefined;
let nextCachedOpen:"normal"|"hold"|"holdError"|"error"|"missing"|"malformed"="normal",releaseCachedOpen:(()=>void)|undefined;
const searchGenerations=new Map<string,number>();
interface SearchContext {thread:ThreadKey;query:string;zone:number;offset:number;generation:number;targets:Map<string,string>}
const searchContexts=new Map<string,SearchContext>();
interface PreviewContext {thread:ThreadKey;generation:number;targets:Map<string,string>}
const previewContexts=new Map<string,PreviewContext>();
let previewNavigationEnabled=false,previewCounter=0,nextPreviewProof:"normal"|"malformed"|"expired"="normal";
type SavedCapability=NonNullable<PluginSummary["capabilities"]>[string]|undefined;
let originalPreviewCapabilities:{pins:SavedCapability;media:SavedCapability}|null=null;
function cachedRows(thread:ThreadKey){return records.get(thread.accountId)!.filter(row=>thread.topicId===null||row.topicId===thread.topicId);}
const viewerOwnerTokens=new Map<string,string>();let viewerOwnerSerial=0;
function historyOwner(accountId:string){return {accountId,sessionId:"a".repeat(32),contextToken:viewerOwnerTokens.get(accountId)??(accountId==="Alpha"?"b":"c").repeat(32)};}
function actualHistory(thread:ThreadKey,rows:Message[],target:string|null=null):HistoryPage {
  return {target,items:structuredClone(rows).map(message=>({kind:"message" as const,message})),moreOlder:target!==null,moreNewer:target!==null,
    ownerContext:historyOwner(thread.accountId)};
}
const records = new Map<string, Message[]>();
let conversationReadEnabled = false, readGhost = false, readSerial = 0, readCompleted = 0, readProofSerial = 0;
const conversationReadProofs = new Map<string, ReplySelection>();
const conversationUnreadMarks = new Set<string>();
const conversationUnreadCounts = new Map<string, number>();
let holdReadChatSummary = false, releaseReadChatSummary: (() => void) | undefined;
let nextConversationRead: "ack" | "hold" | "stale" | "unknown" = "ack";
let releaseConversationRead: (() => void) | undefined;
const conversationReadCalls: CoreRequest[] = [], nativeReadCalls: CoreRequest[] = [];
let readHistoryShape: { thread: ThreadKey; shape: "earlierGap" | "tailGap" | "targeted" } | null = null;

let viewerEnabled=false,viewerSerial=0,nextViewer:"normal"|"hold"|"missing"|"unsupported"|"malformed"|"decode"="normal",releaseViewer:(()=>void)|undefined;
let viewerOriginal:Map<string,Message[]>|null=null;
let holdViewerClose=false,releaseViewerClose:(()=>void)|undefined;
let galleryActionsEnabled=false, galleryForwardReview: ThreadKey | null = null;
const galleryActionCalls: CoreRequest[] = [], gallerySaveJobs: MediaJob[] = [];
const gallerySaveSession = "gallery-save-session", galleryForwardContext = "f".repeat(32);
let heldViewerHistory: { thread: ThreadKey; release?: () => void } | null = null;
const viewerCalls:CoreRequest[]=[],viewerCloses:string[]=[];
const viewerSources=new Map<string,{blob:Blob;kind:CachedMediaDescriptor["kind"]}>(),viewerAssets=new Map<string,Promise<Blob>>();
const viewerResources:{resource:unknown;descriptor:CachedMediaDescriptor}[]=[];let forgedDisposals=0,viewerSourceCalls=0;
let viewerUnsafeRevocations=0,restoreViewerRevoke:(()=>void)|undefined;
let nextViewerSource:"normal"|"hold"|"wrongLength"|"wrongMime"|"badBody"|"forged"|"error"="normal",releaseViewerSource:(()=>void)|undefined;
// Deliberately synthetic browser assets. They exercise renderer UX only, not
// App CacheFile/FD containment, native protocol transport or WebKit codecs.
function syntheticViewerAsset(kind:CachedMediaDescriptor["kind"]):Promise<Blob>{
  let existing=viewerAssets.get(kind);if(existing)return existing;
  existing=(async()=>{
    if(kind==="audio"){
      const buffer=new ArrayBuffer(44+16000),view=new DataView(buffer),write=(offset:number,value:string)=>{for(let index=0;index<value.length;++index)view.setUint8(offset+index,value.charCodeAt(index));};
      write(0,"RIFF");view.setUint32(4,buffer.byteLength-8,true);write(8,"WAVEfmt ");view.setUint32(16,16,true);view.setUint16(20,1,true);view.setUint16(22,1,true);
      view.setUint32(24,8000,true);view.setUint32(28,16000,true);view.setUint16(32,2,true);view.setUint16(34,16,true);write(36,"data");view.setUint32(40,16000,true);
      return new Blob([buffer],{type:"audio/wav"});
    }
    const canvas=document.createElement("canvas");canvas.width=32;canvas.height=24;const context=canvas.getContext("2d")!;
    context.fillStyle="#40a7e3";context.fillRect(0,0,32,24);
    if(kind==="image")return await new Promise<Blob>((resolve,reject)=>canvas.toBlob(value=>value?resolve(value):reject(Error("synthetic PNG failed")),"image/png"));
    return await new Promise<Blob>((resolve,reject)=>{
      const stream=canvas.captureStream(10),recorder=new MediaRecorder(stream,{mimeType:"video/webm;codecs=vp8"}),chunks:Blob[]=[];
      let frame=0;const timer=setInterval(()=>{context.fillStyle=++frame%2?"#52b440":"#40a7e3";context.fillRect(0,0,32,24);},50);
      const stop=()=>{clearInterval(timer);stream.getTracks().forEach(track=>track.stop());};
      recorder.ondataavailable=event=>{if(event.data.size)chunks.push(event.data);};recorder.onerror=()=>{stop();reject(Error("synthetic WebM failed"));};
      recorder.onstop=()=>{stop();resolve(new Blob(chunks,{type:"video/webm"}));};recorder.start();setTimeout(()=>{if(recorder.state!=="inactive")recorder.stop();},300);
    });
  })();viewerAssets.set(kind,existing);return existing;
}
let stickerVideoAsset:Promise<Blob>|undefined;
function syntheticStickerVideo():Promise<Blob>{
  // Shared cloud-generated native smoke fixture: VP9+alpha, no audio, 512px.
  // This literal fixture fetch never participates in the product adapter.
  return stickerVideoAsset??=(async()=>{const response=await fetch("/sticker-smoke-vp9-alpha.webm");if(!response.ok)throw Error("VP9 fixture unavailable");return new Blob([await response.arrayBuffer()],{type:"video/webm"});})();
}
let contrastOriginal: Message[] | null = null;
for (const account of accounts) {
  records.set(account.accountId, [
    { rowKey: "1", messageId: "outgoing", topicId: null, direction: "out", senderName: null, sentAt: "0", text: account.accountId + " original 😀", entities: [{ type: "bold", offset: 0, length: 5 }], mediaKind: null, edited: false, deleted: false, delivery: "sent", replyTo: null },
    { rowKey: "2", messageId: "incoming", topicId: "topic-1", direction: "in", senderName: "Fixture sender", sentAt: "1", text: account.accountId + " incoming", entities: [], mediaKind: null, edited: false, deleted: false, delivery: null, replyTo: null },
    { rowKey: "3", messageId: "local:fixture", topicId: null, direction: "out", senderName: null, sentAt: "2", text: "Provisional", entities: [], mediaKind: null, edited: false, deleted: false, delivery: "sending", replyTo: null },
  ]);
}
function publish(accountId: string) { listeners.forEach(listener => listener({ kind: "account", accountId })); }
function setConversationUnreadCount(thread:ThreadKey,count:number) {
  if(thread.topicId===null)conversationUnreadCounts.set(thread.accountId,count);
  else {
    const topic=topicCache.get(thread.accountId)?.find(item=>item.thread.topicId===thread.topicId);
    if(!topic)throw Error("Expected a cached topic for the read receipt fixture");
    topic.unreadCount=String(count);
  }
}
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "chat", topicId: chatScopes.get(accountId)?.topicId??null }, title: accountId + " chat", kind: chatScopes.get(accountId)?.kind??"group", archived: false, pinned: false, muted: false,
    isForum: forums.has(accountId)?true:null, canPost: forumPosting.has(accountId)?forumPosting.get(accountId)!:true, unreadCount: conversationUnreadCounts.get(accountId)??0, markedUnread: conversationUnreadMarks.has(accountId), lastMessageAt: "0", lastMessagePreview: "Synthetic conversation", lastMessageKind: null };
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
function navigationPreviewPage(thread:ThreadKey):PinnedPage {
  const rows=cachedRows(thread).filter(row=>row.messageId.startsWith("cached-")).slice(-2),token="preview-session-"+(++previewCounter);
  previewContexts.set(token,{thread:structuredClone(thread),generation:searchGenerations.get(thread.accountId)??0,targets:new Map(rows.map(row=>[row.messageId,row.rowKey]))});
  const items:PinnedPreview[]=rows.map(row=>({messageId:row.messageId,topicId:row.topicId,direction:row.direction,sentAt:row.sentAt,senderName:"Preview sender",
    text:"Preview secret caption <literal> "+row.messageId,entities:[{type:"spoiler",offset:0,length:7}],mediaKind:"document",
    attachment:{kind:"document",name:"private preview file.txt",mime:"text/plain",bytes:"7",width:null,height:null,durationSeconds:null,hasSpoiler:true},cachedContext:token}));
  items.push({messageId:"uncached-preview",topicId:thread.topicId,direction:"in",sentAt:"0",senderName:null,text:"Remote-only preview",entities:[],mediaKind:null,attachment:null,cachedContext:null});
  items.push({messageId:"old-fixture-preview",topicId:thread.topicId,direction:"in",sentAt:"0",senderName:null,text:"Old fixture without proof",entities:[],mediaKind:null,attachment:null});
  const mode=nextPreviewProof;nextPreviewProof="normal";
  if(mode==="expired")previewContexts.delete(token);
  if(mode==="malformed"&&items[0])items[0].cachedContext=3 as unknown as string;
  return {thread:structuredClone(thread),items,nextCursor:null};
}
async function topicMutation(request:CoreRequest,effect:()=>TopicSummary):Promise<TopicSummary>{
  const params=request.params as {thread:ThreadKey;actionContext:string};
  const proof=topicProofs.get(params.actionContext),key=JSON.stringify([params.thread.accountId,params.thread.chatId]);
  if(topicMutationBusy.has(key))throw {code:"conflict"};
  if(!proof||proof.parent.accountId!==params.thread.accountId||proof.parent.chatId!==params.thread.chatId
    ||proof.epoch!==(topicRunEpoch.get(params.thread.accountId)??0)
    ||params.thread.topicId!==null&&proof.issued.get(params.thread.topicId)!==topicCache.get(params.thread.accountId)?.find(row=>row.thread.topicId===params.thread.topicId))throw {code:"conflict"};
  if(request.method!=="createChatTopic"&&(!params.thread.topicId||!proof.issued.has(params.thread.topicId)))throw {code:"conflict"};
  topicProofs.delete(params.actionContext);topicMutationBusy.add(key);topicManagementCalls.push(structuredClone(request));
  const mode=nextTopicMutation;nextTopicMutation="normal";
  try{
    if(mode==="reject")throw {code:"unsupported",message:"private native rights refusal"};
    const observed=effect();publishTopics(params.thread.accountId); // Own canonical commit precedes valid mutation reply.
    const result=structuredClone(observed);
    if(mode==="hold")await new Promise<void>(resolve=>{releaseTopicMutation=resolve;});
    if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true,message:"private possible dispatch"};
    if(mode==="foreign")result.thread.accountId="foreign";
    if(mode==="wrongColor")result.iconColor=result.iconColor===0x6fb9f0?0xffd67e:0x6fb9f0;
    return result;
  }finally{topicMutationBusy.delete(key);}
}
const client: CoreClient = {
  reviewAccountSignOut:accountSignOut.read,discardAccountSignOut:accountSignOut.discard,signOutAccount:accountSignOut.apply,accountSignOutStatus:accountSignOut.status,
  reviewFolderRules:folderRules.read,discardFolderRules:folderRules.discard,setChatFolderRules:folderRules.apply,folderRulesStatus:folderRules.status,
  reviewPinnedOrder:pinnedOrder.read,discardPinnedOrder:pinnedOrder.discard,reorderPinnedChats:pinnedOrder.apply,pinnedOrderStatus:pinnedOrder.status,
  ...historyClear.methods,
  ...groupMetadata.methods,
  ...groupMemberBan.methods,
  ...groupMemberAdmin.methods,
  ...groupJoinRequests.methods,
  ...groupMemberInvite.methods,
  ...groupPermissions.methods,
  ...groupInviteLink.methods,
  ...creation.methods,
  ...joining.methods,
  ...groupPhoto.methods,
  ...photoUpload.methods,
  ...groupSlowMode.methods,
  ...manualFolders.methods,
  ...leaving.methods,
  readOwnProfileEdit:ownProfile.read,reviewOwnProfileUpdate:ownProfile.review,updateOwnProfile:ownProfile.update,ownProfileUpdateStatus:ownProfile.status,discardOwnProfileUpdate:ownProfile.discard,
  openProfilePhoto:async params=>{
    const proof=profilePhotoProofs.get(params.photoContext);
    if(!profilePhotosEnabled||!viewerEnabled||!proof||proof.accountId!==params.accountId)throw {code:"conflict"};
    profilePhotoCalls.push(structuredClone({method:"openProfilePhoto",params}));const mode=nextProfilePhoto;nextProfilePhoto="normal";
    if(mode==="unsupported")throw {code:"unsupported",message:"private native payload"};
    if(mode==="empty")return {accountId:params.accountId,userId:proof.userId,descriptor:null};
    if(viewerSources.size>=2)throw {code:"conflict"};
    const canvas=document.createElement("canvas");canvas.width=320;canvas.height=240;const ink=canvas.getContext("2d")!;
    ink.fillStyle="#263f54";ink.fillRect(0,0,320,240);ink.fillStyle="#75bed5";ink.beginPath();ink.arc(160,88,45,0,2*Math.PI);ink.fill();ink.beginPath();ink.ellipse(160,225,95,75,0,0,2*Math.PI);ink.fill();
    const blob=mode==="decode"?new Blob([new Uint8Array([137,80,78,71,13,10,26,10])],{type:"image/png"}):await new Promise<Blob>((resolve,reject)=>canvas.toBlob(value=>value?resolve(value):reject(Error("Synthetic photo failed")),"image/png"));
    const sessionId=(++viewerSerial).toString(16).padStart(32,"0");viewerSources.set(sessionId,{blob,kind:"image"});
    const descriptor:CachedMediaDescriptor={sessionId,kind:"image",mime:"image/png",byteLength:String(blob.size)};
    const result={accountId:mode==="foreign"?"foreign":params.accountId,userId:mode==="wrongUser"?"999":proof.userId,descriptor};
    if(mode==="malformed")descriptor.mime="image/svg+xml";
    if(mode==="hold")await new Promise<void>(resolve=>{releaseProfilePhoto=resolve;});return result;
  },
  openCachedMedia:async params=>{
    viewerCalls.push(structuredClone({method:"openCachedMedia",params}));const row=cachedRows(params.thread).find(item=>item.messageId===params.selection.messageId&&item.rowKey===params.selection.rowKey);
    if(!viewerEnabled||!row||row.deleted||row.messageId.startsWith("local:")||params.selection.ownerContext.accountId!==params.thread.accountId||params.selection.ownerContext.sessionId!=="a".repeat(32)
      ||params.selection.ownerContext.contextToken!==historyOwner(params.thread.accountId).contextToken)throw {code:"conflict"};
    const mode=nextViewer;nextViewer="normal";if(mode==="missing"||(row.messageId==="viewer-uncached"||row.messageId==="viewer-voice-missing"))throw {code:"not_found",reason:"notCached"};if(mode==="unsupported")throw {code:"unsupported"};
    if(viewerSources.size>=2)throw {code:"conflict"};
    const member=row.attachments?.find(item=>item.attachmentId===params.attachmentId);
    if(row.attachments && !member || params.attachmentId!==undefined && !member)throw {code:"conflict"};
    if(params.galleryFingerprint!==undefined&&params.galleryFingerprint!==cachedMediaFingerprint(row,params.attachmentId))throw {code:"conflict"};
    const mediaKind=member?.kind??row.mediaKind;
    const kind:CachedMediaDescriptor["kind"]=mediaKind==="voice"||mediaKind==="music"?"audio":mediaKind==="video"?"video":"image";
    const blob=mode==="decode"?new Blob([new Uint8Array([137,80,78,71,13,10,26,10])],{type:"image/png"}):await syntheticViewerAsset(kind);
    const sessionId=(++viewerSerial).toString(16).padStart(32,"0");viewerSources.set(sessionId,{blob,kind});
    const value:CachedMediaDescriptor={sessionId,kind,mime:kind==="image"?"image/png":kind==="audio"?"audio/wav":"video/webm",byteLength:String(blob.size)};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseViewer=resolve;});if(mode==="malformed")value.mime="image/svg+xml";return value;
  },
  closeCachedMedia:async({sessionId})=>{
    if(!savedGifs.close(sessionId)){
      viewerCloses.push(sessionId);
      if(holdViewerClose){holdViewerClose=false;await new Promise<void>(resolve=>{releaseViewerClose=resolve;});}
      viewerSources.delete(sessionId);
    }
    return null;
  },
  reviewMessageForward: async params => {
    galleryActionCalls.push(structuredClone({ method: "reviewMessageForward", params }));
    const item = cachedRows(params.thread).find(row => row.messageId === params.selection.messageId && row.rowKey === params.selection.rowKey);
    if (!galleryActionsEnabled || viewerSources.size || !item || item.topicId !== params.thread.topicId
      || JSON.stringify(params.selection.ownerContext) !== JSON.stringify(historyOwner(params.thread.accountId))) throw { code: "conflict" };
    galleryForwardReview = structuredClone(params.thread);
    return { accountId: params.thread.accountId, messageId: item.messageId, recipients: [
      { chatId: "gallery-recipient", title: "Gallery recipient", kind: "dm" },
    ], context: galleryForwardContext, more: false };
  },
  forwardMessage: async params => {
    galleryActionCalls.push(structuredClone({ method: "forwardMessage", params }));
    if (!galleryActionsEnabled || viewerSources.size || params.context !== galleryForwardContext
      || params.targetChatId !== "gallery-recipient" || JSON.stringify(params.thread) !== JSON.stringify(galleryForwardReview)) throw { code: "conflict" };
    galleryForwardReview = null;
    return null;
  },
  listCommonChats:async params=>{
    commonCalls.push(structuredClone({method:"listCommonChats",params}));const context=controlContext(params.accountId,params.userContext),mode=nextCommon;nextCommon="normal";
    if(!userControlsEnabled||context.source!=="profile"||params.limit!==32)throw {code:"invalid_request"};
    const result:CommonChatsView={accountId:params.accountId,userId:[...context.users.keys()][0],coverage:"prefix",limit:32,
      items:[{chatId:"uncached-common-private-id",kind:"group",title:"Literal common <script> group",username:null,isForum:null}]};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseCommon=resolve;});if(mode==="error")throw {code:"unavailable"};
    if(mode==="empty")result.items=[];if(mode==="foreign")result.userId="foreign";return result;
  },
  listBlockedUsers:async params=>{
    blockedCalls.push(structuredClone({method:"listBlockedUsers",params}));const mode=nextBlocked;nextBlocked="normal";
    if(!userControlsEnabled||params.limit!==32)throw {code:"invalid_request"};let offset=0;
    if(params.cursor!==null){const context=controlContext(params.accountId,params.cursor);if(context.source!=="list"||context.cursorConsumed)throw {code:"conflict"};context.cursorConsumed=true;offset=context.next;}
    let ids=offset===0?["blocked-private-id",...(blockedState.get(userKey(params.accountId,"sender-private-id"))?["sender-private-id"]:[])]:["id-only-private-user"];
    if(mode==="many")ids=["page-private-user-"+offset];
    const items:BlockedUserSummary[]=ids.map(id=>({userId:id,displayName:id==="id-only-private-user"?null:id==="sender-private-id"?params.accountId+" sender <profile>":"Blocked <script> user",
      firstName:null,lastName:null,username:null,isDeleted:id==="id-only-private-user"?null:false,isBot:id==="id-only-private-user"?null:false}));
    if(mode==="empty"||mode==="short")items.length=0;
    const proof=userContext(params.accountId,new Map(items.map(item=>[item.userId,true])),"list",offset+32,mode!=="readonly");
    const result:BlockedUsersPage={accountId:params.accountId,items,nextCursor:mode==="empty"?null:offset===0||mode==="many"?proof:null,userContext:mode==="readonly"?null:proof};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseBlocked=resolve;});if(mode==="error"||mode==="self")throw {code:"unsupported"};if(mode==="foreign")result.accountId="foreign";return result;
  },
  listBotCommands:async params=>{
    if(!discoveryEnabled)throw {code:"unsupported"};const source=params.source,accountId=source.kind==="lookup"?source.accountId:source.thread.accountId;
    if(source.kind==="lookup"){const proof=botReadProofs.get(source.botContext);if(!proof||proof.accountId!==accountId||proof.generation!==(userGenerations.get(accountId)??0))throw {code:"conflict"};}
    else{const row=cachedRows(source.thread).find(row=>row.messageId===source.selection.messageId&&row.rowKey===source.selection.rowKey);
      if(!row||row.deleted||JSON.stringify(source.selection.ownerContext)!==JSON.stringify(historyOwner(accountId)))throw {code:"conflict"};}
    botCommandCalls.push(structuredClone({method:"listBotCommands",params}));const mode=nextCommandRead;nextCommandRead="normal";
    const scope=source.kind==="sender"?source.scope:"private",value:BotCommandsView={accountId,scope,sourceChatId:source.kind==="sender"&&scope==="conversation"?source.thread.chatId:null,
      commands:[{command:"help",description:"Literal <script> commands & 😀"},{command:"start",description:"Read-only native command"}]};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseCommandRead=resolve;});if(mode==="empty")value.commands=[];if(mode==="foreign")value.accountId="foreign";
    if(mode==="scope")value.scope=scope==="private"?"conversation":"private";if(mode==="malformed")(value as unknown as Record<string,unknown>).commands=null;if(mode==="nonbot")throw {code:"unsupported"};return value;
  },
  getStickerChoicePack:async params=>{
    associatedPackCalls.push(structuredClone({method:"getStickerChoicePack",params}));const proof=associatedContexts.get(params.choicePackContext);
    if(!packManagementEnabled||!proof||proof.accountId!==params.accountId||proof.generation!==(stickerEpochs.get(params.accountId)??0)||!proof.rows.has(params.stickerId))throw {code:"conflict"};
    const original=proof.rows.get(params.stickerId);if(original===null)return null;const mode=nextAssociated;nextAssociated="normal";if(params.sendTarget)checkSendTarget(params.accountId,params.sendTarget);++associatedNativeReads;
    const logical="selected-native-set",generation=proof.generation,serial=++packSerial,rows=new Map<string,string>();
    const items:StickerChoice[]=Array.from({length:2},(_,index)=>{const stickerId="associated-document-"+serial+"-"+index;rows.set(stickerId,"associated-native-doc-"+index);return {stickerId,emoji:"Associated pack sticker "+index,format:"static",width:null,height:null};});
    const previewContext=stickerPreviewsEnabled?"associated-preview-"+serial:null;if(previewContext)thumbnailContexts.set(previewContext,{accountId:params.accountId,source:"pack",generation,rows:new Map(rows)});
    const sendContext=params.sendTarget&&stickerSendingEnabled?"associated-send-"+serial:null;if(sendContext)stickerSendProofs.set(sendContext,{accountId:params.accountId,target:structuredClone(params.sendTarget!),generation,rows:new Map(rows),used:false});
    const installed=mode==="unknown"?null:managedState(params.accountId,logical,false);
    const result:StickerPackChoices={accountId:params.accountId,pack:{packId:original!,title:associatedPackTitle,shortName:null,count:"2",installed},items,coverage:"prefix",actionContext:null,previewContext,clipContext:issueClip(params.accountId,items,"associated-"+serial),sendContext,
      managementContext:mode==="readonly"?null:managementProof(params.accountId,original!,logical,installed!==null)};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseAssociated=resolve;});if(mode==="malformed")(result as unknown as Record<string,unknown>).managementContext=undefined;return result;
  },
  setStickerPackInstalled:async params=>{
    const proof=managementContexts.get(params.managementContext);if(!packManagementEnabled||!plugin.capabilities?.["stickers.manage"]||stickerWriting.has(params.accountId)||!proof||proof.used||proof.accountId!==params.accountId||proof.packId!==params.packId||proof.generation!==(stickerEpochs.get(params.accountId)??0)||typeof params.installed!=="boolean")throw {code:"conflict"};
    proof.used=true;if(document.querySelector('.sticker-static-preview :is(img,video)[src]'))++packWritesWithAttachedImage;
    packManagementCalls.push(structuredClone({method:"setStickerPackInstalled",params}));stickerEpochs.set(params.accountId,proof.generation+1);stickerWriting.add(params.accountId);const mode=nextPackManagement;nextPackManagement="normal";
    try{if(mode==="hold")await new Promise<void>(resolve=>{releasePackManagement=resolve;});if(mode==="refused")throw {code:"unsupported"};packInstallation.set(JSON.stringify([params.accountId,proof.logical]),params.installed);
      if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true};if(mode==="malformed")return {} as unknown as null;return null;
    }finally{stickerWriting.delete(params.accountId);}
  },
  searchStickerPacks:async params=>{
    if(!packSearchEnabled||!plugin.capabilities?.["stickers.search"]||typeof params.query!=="string"||params.query.length===0||new TextEncoder().encode(params.query).length>8192)throw {code:"invalid_request"};
    packSearchCalls.push(structuredClone({method:"searchStickerPacks",params}));const mode=nextPackSearch;nextPackSearch="normal";const generation=stickerEpochs.get(params.accountId)??0,serial=++packSerial;
    const items:StickerPackSummary[]=Array.from({length:70},(_,index)=>({packId:"issued-search-pack-"+serial+"-"+index,title:"Search <pack> "+index,shortName:null,count:index===0?"18446744073709551615":null,installed:index===0?managedState(params.accountId,"searched-native-set",false):null}));
    for(const row of items)packLogicalOrigins.set(row.packId,"searched-native-set");if(mode==="empty")items.length=0;
    const packContext=mode==="readonly"||!plugin.capabilities?.stickers?null:"search-pack-proof-"+serial;
    if(packContext)packContexts.set(packContext,{accountId:params.accountId,generation,source:"search",query:params.query,rows:new Map(items.map(row=>[row.packId,structuredClone(row)]))});
    const result:StickerPackSearch={accountId:params.accountId,query:params.query,items,coverage:"prefix",packContext};
    if(mode==="hold")await new Promise<void>(resolve=>{releasePackSearch=resolve;});if(mode==="echo")result.query=params.query.trim()+" changed";
    if(mode==="malformed"&&items[69])(items[69] as unknown as Record<string,unknown>).path="file:///private-hidden-suffix";if(mode==="error")throw {code:"unsupported"};return result;
  },
  listInstalledStickerPacks:async params=>{
    if(!packsEnabled||!plugin.capabilities?.stickers)throw {code:"unsupported"};installedPackCalls.push(structuredClone({method:"listInstalledStickerPacks",params}));
    const generation=stickerEpochs.get(params.accountId)??0,serial=++packSerial,mode=nextPackList;nextPackList="normal";
    const items:StickerPackSummary[]=Array.from({length:70},(_,index)=>({packId:"issued-pack-"+serial+"-"+index,title:"Installed <pack> "+index,
      shortName:index===0?"literal_pack_name":null,count:index===0?"18446744073709551615":null,installed:index===0?true:null}));
    for(const row of items)packLogicalOrigins.set(row.packId,"installed-native-set");
    if(packManagementEnabled&&managedState(params.accountId,"selected-native-set",false)){const packId="installed-associated-"+serial;items.unshift({packId,title:"Associated <ordinary pack>",shortName:null,count:"2",installed:true});packLogicalOrigins.set(packId,"selected-native-set");}
    const packContext=mode==="readonly"?null:"installed-pack-proof-"+serial;
    if(packContext)packContexts.set(packContext,{accountId:params.accountId,generation,source:"installed",rows:new Map(items.map(row=>[row.packId,structuredClone(row)]))});
    const result:InstalledStickerPacks={accountId:params.accountId,items,coverage:"prefix",packContext};
    if(mode==="hold")await new Promise<void>(resolve=>{releasePackList=resolve;});
    if(mode==="malformed")(result.items[69] as unknown as Record<string,unknown>).path="file:///never-visible";
    return result;
  },
  getStickerPackChoices:async params=>{
    if(!packsEnabled||!plugin.capabilities?.stickers)throw {code:"unsupported"};packDetailCalls.push(structuredClone({method:"getStickerPackChoices",params}));
    const proof=packContexts.get(params.packContext),original=proof?.rows.get(params.packId),generation=stickerEpochs.get(params.accountId)??0;
    if(!proof||!original||proof.accountId!==params.accountId||proof.generation!==generation)throw {code:"conflict"};
    if(params.sendTarget)checkSendTarget(params.accountId,params.sendTarget);
    const serial=++packSerial,mode=nextPackDetail;nextPackDetail="normal";const rows=new Map<string,string>();
    const items:StickerChoice[]=Array.from({length:70},(_,index)=>{const stickerId="issued-pack-document-"+serial+"-"+index;rows.set(stickerId,"actual-pack-doc-"+index);
      return {stickerId,emoji:"Actual pack sticker "+index,format:index%3===0?"static":index%3===1?"animated":"video",width:null,height:128};});
    const previewContext=mode!=="nullProof"&&stickerPreviewsEnabled?"pack-preview-"+serial:null;
    if(previewContext)thumbnailContexts.set(previewContext,{accountId:params.accountId,source:"pack",generation,rows:new Map(rows)});
    const sendContext=mode!=="nullProof"&&stickerSendingEnabled&&params.sendTarget?"pack-send-"+serial:null;
    if(sendContext)stickerSendProofs.set(sendContext,{accountId:params.accountId,target:structuredClone(params.sendTarget!),generation,rows:new Map(rows),used:false});
    const logical=packLogicalOrigins.get(params.packId)??"installed-native-set",installed=packManagementEnabled?managedState(params.accountId,logical,logical!=="searched-native-set"):false;
    const result:StickerPackChoices={accountId:params.accountId,pack:{...original,title:logical==="searched-native-set"?"Searched <ordinary pack>":packManagementEnabled&&logical==="selected-native-set"?"Associated <ordinary pack>":"Actual detail <title>",installed,count:"70"},items,coverage:"prefix",actionContext:null,previewContext,clipContext:mode==="nullProof"?null:issueClip(params.accountId,items,"pack-"+serial),sendContext,managementContext:managementProof(params.accountId,params.packId,logical,true)};
    if(mode==="hold")await new Promise<void>(resolve=>{releasePackDetail=resolve;});
    if(mode==="malformed")result.pack.packId="reissued-but-not-the-requested-id";
    return result;
  },
  listStickerSendReceipts:async params=>{
    pastStickerCalls.push(structuredClone({method:"listStickerSendReceipts",params}));if(params.limit!==32||!Object.hasOwn(params,"cursor"))throw {code:"invalid_request"};
    const rows=coldRows(params.accountId),generation=pastGeneration,mode=nextPastSticker;nextPastSticker="normal";
    const old=params.cursor===null?null:pastCursors.get(params.cursor);if(params.cursor!==null&&(!old||old.accountId!==params.accountId||old.generation!==generation))throw {code:"conflict"};
    const highWater=old?.highWater??rows.length,before=old?.before??highWater,start=Math.max(0,before-32),items=structuredClone(rows.slice(start,before).reverse());
    const nextCursor=start>0?"saved-page-"+(++pastSerial):null;if(nextCursor)pastCursors.set(nextCursor,{accountId:params.accountId,highWater,before:start,generation});
    const result:PastStickerReceiptPage={accountId:params.accountId,source:"cachedJournal",historicalOnly:true,items,nextCursor};
    if(mode==="hold")await new Promise<void>(resolve=>{releasePastSticker=resolve;});
    if(mode==="malformed"&&items[0])(items[0] as unknown as Record<string,unknown>).requestKey="must-not-be-rendered";
    if(mode==="foreign")result.accountId="foreign";
    return result;
  },
  enqueueSticker:async params=>{stickerSendCalls.push(structuredClone({method:"enqueueSticker",params}));const identity=sendIdentity(params),old=stickerJournal.get(sendKey(params));
    if(old){if(sendIdentity(old.intent)!==identity)throw {code:"conflict"};return structuredClone(old.receipt);}
    const mode=nextStickerSend;nextStickerSend="normal";if(mode==="busy")throw {code:"conflict"};
    const proof=stickerSendProofs.get(params.sendContext);if(!stickerSendingEnabled||plugin.capabilities?.["stickers.send"]!==true||!proof||proof.used||proof.accountId!==params.thread.accountId||proof.generation!==(stickerEpochs.get(params.thread.accountId)??0)
      ||!proof.rows.has(params.stickerId)||JSON.stringify(proof.target)!==JSON.stringify({thread:params.thread,replyTo:params.replyTo}))throw {code:"conflict"};
    checkSendTarget(params.thread.accountId,proof.target);proof.used=true;
    const record={intent:structuredClone(params),receipt:{requestKey:params.requestKey,status:"pending" as const,sendId:null,messageId:null,errorCode:null} as StickerSendReceipt};stickerJournal.set(sendKey(params),record);
    if(mode==="hold")await new Promise<void>(resolve=>{releaseStickerSend=resolve;});const sendId=(++stickerSendSerial).toString(16).padStart(32,"0");
    record.receipt={requestKey:params.requestKey,status:mode==="refused"?"refused":mode==="unknown"?"unknown":"queued",sendId,messageId:null,errorCode:mode==="refused"?"unsupported":mode==="unknown"?"outcomeUnknown":null};
    if(mode!=="refused")++stickerFrames;publish(params.thread.accountId);
    if(mode==="lost")throw {code:"unavailable",outcomeUnknown:true};if(mode==="malformed")return {...record.receipt,requestKey:"foreign"};return structuredClone(record.receipt);},
  getStickerAdmission:async params=>{stickerReceiptCalls.push(structuredClone({method:"getStickerAdmission",params}));const record=stickerJournal.get(sendKey(params)),mode=nextStickerReceipt;nextStickerReceipt="normal";
    if(!record||sendIdentity(record.intent)!==sendIdentity(params)||mode==="missing")return unknownStickerReceipt(params.requestKey);
    if(mode==="sent"&&record.receipt.status==="queued"){
      const messageId=String(100000+Number(BigInt("0x"+record.receipt.sendId!)));record.receipt={...record.receipt,status:"sent",messageId,errorCode:null};
      records.get(params.thread.accountId)!.push({rowKey:messageId,messageId,topicId:params.thread.topicId,direction:"out",senderName:null,sentAt:String(5000+stickerSendSerial),text:"Synthetic actual native sticker result",entities:[],mediaKind:"sticker",edited:false,deleted:false,delivery:"sent",replyTo:params.replyTo?{messageId:params.replyTo.messageId,chatId:null}:null});stickerMessageIds.add(JSON.stringify([params.thread.accountId,messageId]));publish(params.thread.accountId);
    }
    const value=structuredClone(record.receipt);if(mode==="hold")await new Promise<void>(resolve=>{releaseStickerReceipt=resolve;});if(mode==="malformed")return {...value,extra:"private"} as StickerSendReceipt;return value;},
  openStickerClip:async params=>{clipCalls.push(structuredClone({method:"openStickerClip",params}));const proof=clipContexts.get(params.clipContext);
    if(!stickerVideosEnabled||plugin.capabilities?.stickers!==true||!proof||proof.accountId!==params.accountId||proof.generation!==(stickerEpochs.get(params.accountId)??0)||!proof.rows.has(params.stickerId))throw {code:"conflict"};
    const mode=nextClip;nextClip="normal";if(mode==="missing")throw {code:"not_found"};if(mode==="error")throw {code:"unavailable"};if(viewerSources.size>=2)throw {code:"conflict"};
    const blob=mode==="decode"?new Blob([new Uint8Array([0,1,2,3])],{type:"video/webm"}):await syntheticStickerVideo();
    const sessionId=(++viewerSerial).toString(16).padStart(32,"0");viewerSources.set(sessionId,{blob,kind:"video"});
    if(mode==="hold")await new Promise<void>(resolve=>{releaseClip=resolve;});
    if(proof.generation!==(stickerEpochs.get(params.accountId)??0)){viewerSources.delete(sessionId);throw {code:"conflict"};}
    return {sessionId,kind:mode==="kind"?"image":"video",mime:mode==="kind"?"image/png":"video/webm",byteLength:mode==="large"?"8388609":String(blob.size)};},
  listSavedGifs: savedGifs.list,
  openSavedGif: savedGifs.open,
  openStickerThumbnail:async params=>{thumbnailCalls.push(structuredClone({method:"openStickerThumbnail",params}));const proof=thumbnailContexts.get(params.previewContext);
    if(!stickerPreviewsEnabled||plugin.capabilities?.stickers!==true||!proof||proof.accountId!==params.accountId||proof.generation!==(stickerEpochs.get(params.accountId)??0)||!proof.rows.has(params.stickerId))throw {code:"conflict"};
    const mode=nextThumbnail;nextThumbnail="normal";if(mode==="missing")throw {code:"not_found"};if(mode==="error")throw {code:"unavailable",message:"private thumbnail source"};if(viewerSources.size>=2)throw {code:"conflict"};
    const blob=mode==="decode"?new Blob([new Uint8Array([137,80,78,71,13,10,26,10])],{type:"image/png"}):await syntheticViewerAsset("image");
    const sessionId=(++viewerSerial).toString(16).padStart(32,"0");viewerSources.set(sessionId,{blob,kind:"image"});
    if(mode==="hold")await new Promise<void>(resolve=>{releaseThumbnail=resolve;});
    if(proof.generation!==(stickerEpochs.get(params.accountId)??0)){viewerSources.delete(sessionId);throw {code:"conflict"};}
    return {sessionId,kind:mode==="kind"?"audio":"image",mime:mode==="kind"?"audio/wav":"image/png",byteLength:mode==="large"?"2097153":String(blob.size)};},
  listStickerChoices:async params=>{
    if(!stickerChoicesEnabled||stickerWriting.has(params.accountId)||plugin.capabilities?.[params.source==="recent"?"stickers":"stickers.favorites"]!==true)throw {code:"unsupported"};
    stickerListCalls.push(structuredClone({method:"listStickerChoices",params}));const mode=nextStickerList;nextStickerList="normal";const generation=stickerEpochs.get(params.accountId)??0,serial=++stickerSerial;
    const documents=params.source==="recent"?["shared-ordinary-document","unlabelled-document"]:[...favoritesFor(params.accountId)];
    const rows=new Map<string,string>(),items:StickerChoice[]=documents.map((document,index):StickerChoice=>{const stickerId="issued-"+params.source+"-"+serial+"-"+index;rows.set(stickerId,document);
      return {stickerId,emoji:document==="unlabelled-document"?null:"Literal <sticker> 😀",format:document==="unlabelled-document"?"animated":stickerVideosEnabled?"video":"static",width:document==="unlabelled-document"?null:128,height:128};});
    if(mode==="many"||mode==="max"){items.length=0;rows.clear();for(let index=0;index<(mode==="many"?70:200);++index){const stickerId="issued-"+params.source+"-"+serial+"-"+index;rows.set(stickerId,"document-"+index);items.push({stickerId,emoji:"Observed sticker "+index,format:index%2?"video":"static",width:null,height:null});}}
    if(mode==="empty"){items.length=0;rows.clear();}if(mode==="long"&&items[0])items[0].emoji="Long literal <sticker> "+"длинная подпись ".repeat(30);
    const actionContext=mode==="readonly"||plugin.capabilities?.["stickers.favorites"]!==true?null:"sticker-proof-"+serial;
    if(actionContext)stickerContexts.set(actionContext,{accountId:params.accountId,source:params.source,generation,rows,used:false});
    const previewContext=stickerPreviewsEnabled&&mode!=="noPreview"&&plugin.capabilities?.stickers===true?"sticker-preview-"+serial:null;
    if(previewContext)thumbnailContexts.set(previewContext,{accountId:params.accountId,source:params.source,generation,rows:new Map(rows)});
    if(params.sendTarget)checkSendTarget(params.accountId,params.sendTarget);
    const sendContext=stickerSendingEnabled&&params.sendTarget&&mode!=="noSend"&&plugin.capabilities?.["stickers.send"]===true?"sticker-send-"+serial:null;
    if(sendContext)stickerSendProofs.set(sendContext,{accountId:params.accountId,target:structuredClone(params.sendTarget!),generation,rows:new Map(rows),used:false});
    const choicePackContext=packManagementEnabled&&plugin.capabilities?.stickers?"choice-pack-"+serial:null;
    if(choicePackContext)associatedContexts.set(choicePackContext,{accountId:params.accountId,generation,rows:new Map(items.map((row,index)=>[row.stickerId,index===0?"original-associated-pack-"+serial:null]))});
    const value:StickerChoicesView={accountId:params.accountId,source:params.source,items,coverage:"prefix",actionContext,previewContext,clipContext:issueClip(params.accountId,items,"choices-"+serial),sendContext,choicePackContext};
    if(mode==="duplicate"&&items[0])items.push(items[0]);if(mode==="foreign")value.accountId="foreign";if(mode==="malformed")(value as unknown as Record<string,unknown>).items=null;
    if(mode==="path"&&items[0])(items[0] as unknown as Record<string,unknown>).path="file:///private-sticker-file";
    if(mode==="hold")await new Promise<void>(resolve=>{releaseStickerList=resolve;});if(generation!==(stickerEpochs.get(params.accountId)??0))throw {code:"conflict"};if(mode==="error")throw {code:"unsupported",message:"private-sticker-error"};return value;
  },
  setStickerFavorite:async params=>{
    if(!stickerChoicesEnabled||stickerWriting.has(params.accountId))throw {code:"conflict"};const proof=stickerContexts.get(params.actionContext);
    if(!proof||proof.used||proof.accountId!==params.accountId||proof.generation!==(stickerEpochs.get(params.accountId)??0)||!proof.rows.has(params.stickerId)||typeof params.favorite!=="boolean"||params.favorite!==(proof.source==="recent"))throw {code:"conflict"};
    if(stickerPreviewsEnabled&&document.querySelector('.sticker-static-preview :is(img,video)[src]'))++thumbnailWritesWithAttachedImage;
    proof.used=true;stickerEpochs.set(params.accountId,proof.generation+1);stickerWriting.add(params.accountId);stickerFavoriteCalls.push(structuredClone({method:"setStickerFavorite",params}));
    const mode=nextStickerWrite;nextStickerWrite="normal";
    try{if(mode==="hold")await new Promise<void>(resolve=>{releaseStickerWrite=resolve;});if(mode==="refused")throw {code:"unsupported",message:"private-sticker-refusal"};
      const document=proof.rows.get(params.stickerId)!;if(params.favorite)favoritesFor(params.accountId).add(document);else favoritesFor(params.accountId).delete(document);
      if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true};if(mode==="malformed")return {} as unknown as null;return null;
    }finally{stickerWriting.delete(params.accountId);}
  },
  listChatFolders:async params=>{if(!foldersEnabled)return {accountId:params.accountId,context:null,status:"cached",items:[]};
    folderCacheCalls.push(structuredClone({method:"listChatFolders",params}));return folderView(params.accountId,"cached");},
  refreshChatFolders:async params=>{requireFolderContext(params.accountId,params.context);
    if(![plugin.capabilities?.folders,plugin.capabilities?.["folders.matching"]].every(value=>value===true||typeof value==="object"&&value!==null&&!Array.isArray(value))||accounts.find(row=>row.accountId===params.accountId)?.phase!=="running")throw {code:"unsupported"};
    folderRefreshCalls.push(structuredClone({method:"refreshChatFolders",params}));const mode=nextFolderRefresh;nextFolderRefresh="normal";
    if(mode==="hold")await new Promise<void>(resolve=>{releaseFolderRefresh=resolve;});if(mode==="error")throw {code:"unavailable",message:"private-folder-error"};
    if(mode==="remove")folderExplicit=false;if(mode==="noDefault")folderDefault=false;++folderRevision;
    const manual=manualFolders.refresh(params.accountId);if(manual){folderExplicit=!manual.deleted;manualCachedTitle=manual.title;}
    const value=folderView(params.accountId,"refreshed");publishFolders(params.accountId);return value;},
  listFolderChats:async params=>{requireFolderContext(params.accountId,params.context);folderMemberCalls.push(structuredClone({method:"listFolderChats",params}));
    const mode=nextFolderMembers;nextFolderMembers="normal";if(params.folderId==="unsupported"||mode==="error")throw {code:"unsupported"};
    const cached=folderRows(params.accountId),byId=new Map(cached.map(row=>[row.thread.chatId,row]));
    // Telegram exclude wins over both explicit include and pin. Generic membership
    // below deliberately unions three explicit source contributions and dedups.
    const excluded=new Set(["excluded-known"]),pins=params.folderId==="explicit"?["pinned-known","excluded-known"]:[];
    const explicit=params.folderId==="explicit"?["archived-known","pinned-known","missing-private-id","excluded-known"]:
      params.folderId==="dynamic"?["archived-known","missing-private-id"]:params.folderId==="generic"?["local-only-known","archived-known","local-only-known"]:params.folderId==="main"?["chat"]:[];
    const included=[...new Set([...pins,...explicit])].filter(id=>!excluded.has(id));
    let known=included.filter(id=>byId.has(id)),unknown=params.folderId==="dynamic"?cached.filter(row=>!included.includes(row.thread.chatId)).length:0;
    if(mode==="many"){for(let index=0;index<201;++index){const chatId="bounded-"+index;byId.set(chatId,{...cached[0],thread:{accountId:params.accountId,chatId,topicId:null},title:"Bounded saved chat "+index});}known=[...byId.keys()].filter(id=>id.startsWith("bounded-"));unknown=0;}
    const term=params.query.trim().toLocaleLowerCase(),matching=known.map(id=>({chat:byId.get(id)!,folderPinned:pins.includes(id)})).filter(row=>!term||(row.chat.title??row.chat.thread.chatId).toLocaleLowerCase().includes(term)||row.chat.lastMessagePreview?.toLocaleLowerCase().includes(term));
    const value:FolderChatsView={...params,items:matching.slice(0,200),stats:{known:String(known.length),unknown:String(unknown),missingExplicit:String(included.filter(id=>!byId.has(id)).length)},truncated:matching.length>200};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseFolderMembers=resolve;});if(mode==="foreign")value.items[0]!.chat.thread.accountId="foreign";return value;},
  listMessageReaders:async params=>{
    const row=cachedRows(params.thread).find(row=>row.messageId===params.selection.messageId&&row.rowKey===params.selection.rowKey);
    if(!messageExtrasEnabled||!row||row.deleted||JSON.stringify(params.selection.ownerContext)!==JSON.stringify(historyOwner(params.thread.accountId)))throw {code:"conflict"};
    messageReaderCalls.push(structuredClone({method:"listMessageReaders",params}));const mode=nextReaderRead;nextReaderRead="normal";
    const value:MessageReadersView={source:structuredClone(params.thread),sourceMessageId:params.selection.messageId,users:[
      {userId:"9007199254740993",name:null,at:null},{userId:"18",name:"Literal <reader> 😀",at:"1735689600000"}]};
    if(mode==="many")value.users=Array.from({length:70},(_,index)=>({userId:String(index+1),name:"Observed reader "+index,at:null}));
    if(mode==="empty")value.users=[];if(mode==="foreign")value.source.accountId="foreign";if(mode==="duplicate")value.users.push(value.users[0]);
    if(mode==="malformed")(value as unknown as Record<string,unknown>).users=null;
    if(mode==="hold")await new Promise<void>(resolve=>{releaseReaderRead=resolve;});if(mode==="error")throw {code:"unsupported",message:"private reader error"};return value;
  },
  translateMessage:async params=>{
    const row=cachedRows(params.thread).find(row=>row.messageId===params.selection.messageId&&row.rowKey===params.selection.rowKey);
    if(!messageExtrasEnabled||!row||row.deleted||JSON.stringify(params.selection.ownerContext)!==JSON.stringify(historyOwner(params.thread.accountId))||!/^[a-z]{2}$/.test(params.toLanguage))throw {code:"conflict"};
    translationCalls.push(structuredClone({method:"translateMessage",params}));const mode=nextTranslationRead;nextTranslationRead="normal";
    const value:MessageTranslationView={source:structuredClone(params.thread),sourceMessageId:params.selection.messageId,toLanguage:params.toLanguage,
      text:"A😀B <translated> & literal",entities:[{type:"spoiler",offset:1,length:2},{type:"bold",offset:5,length:12}],fromLanguage:null};
    if(mode==="plain")value.entities=[];if(mode==="empty"){value.text="";value.entities=[];}
    if(mode==="sourceTag")value.fromLanguage="pt-BR";if(mode==="foreign")value.toLanguage=params.toLanguage==="ru"?"en":"ru";
    if(mode==="split")value.entities=[{type:"spoiler",offset:1,length:1}];
    if(["zero","crossing","deep"].includes(mode)){value.text="private translation spoiler!";const spoiler={type:"spoiler",offset:0,length:27};
      value.entities=mode==="zero"?[spoiler,{type:"bold",offset:0,length:0}]:mode==="crossing"?[{...spoiler,length:7},{type:"bold",offset:1,length:10}]:[spoiler,...Array.from({length:48},()=>({type:"bold",offset:0,length:27}))];}
    if(mode==="malformed")(value as unknown as Record<string,unknown>).entities=null;
    if(mode==="hold")await new Promise<void>(resolve=>{releaseTranslationRead=resolve;});if(mode==="error")throw {code:"unsupported",message:"private translation error"};return value;
  },
  listMessageReplies:async params=>{
    if(!discoveryEnabled||params.limit!==32||!Object.hasOwn(params,"cursor"))throw {code:"invalid_request"};
    const row=cachedRows(params.thread).find(row=>row.messageId===params.selection.messageId&&row.rowKey===params.selection.rowKey);
    if(!row||row.deleted||JSON.stringify(params.selection.ownerContext)!==JSON.stringify(historyOwner(params.thread.accountId)))throw {code:"conflict"};
    messageReplyCalls.push(structuredClone({method:"listMessageReplies",params}));const mode=nextReplyRead;nextReplyRead="normal";const generation=userGenerations.get(params.thread.accountId)??0;
    let peer=chatScopes.get(params.thread.accountId)?.kind==="channel"?"actual-discussion-private-id":params.thread.chatId,offset=0;
    if(params.cursor!==null){const proof=replyReadProofs.get(params.cursor);if(!proof||proof.generation!==generation||JSON.stringify(proof.thread)!==JSON.stringify(params.thread)||proof.selection!==JSON.stringify(params.selection))throw {code:"conflict"};offset=proof.offset;peer=proof.peer;}
    const preview:PinnedPreview={messageId:"reply-"+offset,topicId:peer===params.thread.chatId?params.thread.topicId:null,direction:"in",sentAt:"0",senderName:"Literal <reply sender>",text:"Literal remote <reply> 😀",entities:[],mediaKind:null,attachment:null};
    if(mode==="spoiler"){preview.text="Reply spoiler text";preview.entities=[{type:"spoiler",offset:6,length:7}];preview.mediaKind="document";preview.attachment={kind:"document",name:"Private <reply>.txt",mime:"text/plain",bytes:"7",width:null,height:null,durationSeconds:null,hasSpoiler:true};}
    const value:MessageRepliesView={source:structuredClone(params.thread),sourceMessageId:params.selection.messageId,threadChatId:peer,items:mode==="short"||mode==="empty"?[]:[preview],nextCursor:null};
    if(mode!=="empty"&&(params.cursor===null||mode==="many"||mode==="short")){const token="reply-app-cursor-"+(++discoveryCounter);replyReadProofs.set(token,{thread:structuredClone(params.thread),selection:JSON.stringify(params.selection),peer,offset:offset+1,generation});value.nextCursor=token;}
    if(mode==="hold")await new Promise<void>(resolve=>{releaseReplyRead=resolve;});if(mode==="foreign")value.source.accountId="foreign";if(mode==="peer")value.threadChatId="changed-discussion";
    if(mode==="duplicate")value.items=[{...preview,messageId:"reply-0"}];if(mode==="cycle")value.nextCursor=params.cursor;if(mode==="child")throw {code:"invalid_request"};return value;
  },
  listAccountSessions:async params=>{
    if(!accountSessionsEnabled||sessionWrites.has(params.accountId))throw {code:"conflict"};sessionListCalls.push(structuredClone({method:"listAccountSessions",params}));
    const mode=nextSessionList;nextSessionList="normal";let items=structuredClone(storedSessions(params.accountId));
    if(mode==="many"){items=[sessionRow(params.accountId,"0",true),...Array.from({length:31},(_,index)=>({...sessionRow(params.accountId,"many-"+index),device:"Long literal <device> "+index+" ж".repeat(40)}))];sessionRows.set(params.accountId,structuredClone(items));}
    if(mode==="empty")items=[];if(mode==="noCurrent")items.forEach(row=>{row.current=false;});if(mode==="twoCurrent")items=[sessionRow(params.accountId,"first",true),sessionRow(params.accountId,"second",true)];
    if(mode==="duplicate")items=[sessionRow(params.accountId,"same",true),sessionRow(params.accountId,"same")];
    if(mode==="missing")delete (items[0] as unknown as Record<string,unknown>).official;
    const value:AccountSessionsView={accountId:mode==="foreign"?"foreign":params.accountId,items,sessionContext:mode==="readonly"?null:sessionContext(params.accountId,items)};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseSessionList=resolve;});if(mode==="error")throw {code:"unsupported",message:"private session details"};return value;
  },
  terminateAccountSessions:async params=>{
    const context=sessionContexts.get(params.sessionContext);
    if(!accountSessionsEnabled||!Object.hasOwn(params,"sessionId")||params.sessionId===undefined||!context||context.used||context.accountId!==params.accountId||context.epoch!==(sessionEpochs.get(params.accountId)??0)
      ||params.sessionId!==null&&context.ids.get(params.sessionId)!==false||sessionWrites.has(params.accountId))throw {code:"conflict"};
    context.used=true;sessionWrites.add(params.accountId);sessionEpochs.set(params.accountId,(sessionEpochs.get(params.accountId)??0)+1);sessionTerminationCalls.push(structuredClone({method:"terminateAccountSessions",params}));
    try{const mode=nextSessionTermination;nextSessionTermination="normal";if(mode==="hold")await new Promise<void>(resolve=>{releaseSessionTermination=resolve;});if(mode==="refused")throw {code:"unsupported"};
      const rows=storedSessions(params.accountId);sessionRows.set(params.accountId,rows.filter(row=>params.sessionId===null?row.current:row.sessionId!==params.sessionId));
      if(mode==="unknown")throw {code:"unsupported",outcomeUnknown:true};if(mode==="malformed")return {} as unknown as null;return null;
    }finally{sessionWrites.delete(params.accountId);}
  },
  lookupUsername:async params=>lookupContact(params.accountId,false),
  lookupPhone:async params=>lookupContact(params.accountId,true),
  setContact:async params=>{
    const proof=contactContexts.get(params.contactContext),change=params.change;
    if(!contactManagementEnabled||!proof||proof.accountId!==params.accountId||proof.userId!==params.userId||proof.used||proof.generation!==(userGenerations.get(params.accountId)??0)
      ||proof.member!==(change.kind!=="add"))throw {code:"conflict"};
    proof.used=true;userGenerations.set(params.accountId,(userGenerations.get(params.accountId)??0)+1);contactCalls.push(structuredClone({method:"setContact",params}));
    const mode=nextContactWrite;nextContactWrite="normal";if(mode==="hold")await new Promise<void>(resolve=>{releaseContactWrite=resolve;});if(mode==="refused")throw {code:"unsupported"};
    const user=observedContact(params.accountId,params.userId);user.isContact=change.kind!=="remove";
    if(change.kind!=="remove")for(const field of ["firstName","lastName","phone"] as const){const intent=change.fields[field];if(intent.kind==="set")user[field]=intent.value;}
    contactState.set(userKey(params.accountId,params.userId),user);
    if(mode==="unknown")throw {code:"unsupported",outcomeUnknown:true};if(mode==="malformed")return {} as unknown as null;return null;
  },
  setUserBlocked:async params=>{
    const context=controlContext(params.accountId,params.userContext),observed=context.users.get(params.userId);
    if(!context.writable||context.consumed||typeof observed!=="boolean"||observed===params.blocked||params.userId==="owner-private-id")throw {code:"unsupported"};
    context.consumed=true;userGenerations.set(params.accountId,(userGenerations.get(params.accountId)??0)+1);userControlCalls.push(structuredClone({method:"setUserBlocked",params}));
    const mode=nextUserWrite;nextUserWrite="normal";if(mode==="hold")await new Promise<void>(resolve=>{releaseUserWrite=resolve;});
    if(mode==="refused")throw {code:"unsupported"};blockedState.set(userKey(params.accountId,params.userId),params.blocked);
    if(mode==="unknown")throw {code:"unsupported",outcomeUnknown:true};if(mode==="malformed")return {} as unknown as null;return null;
  },
  createChatTopic:params=>topicMutation({method:"createChatTopic",params},()=>{
    const row=topic(params.thread.accountId,String(createdTopicId++),params.title);row.iconEmoji=null;row.iconColor=params.iconColor;
    row.unreadCount="7";row.lastMessagePreview="Observed canonical metadata";topicCache.get(params.thread.accountId)!.push(row);return row;
  }),
  editChatTopic:params=>topicMutation({method:"editChatTopic",params},()=>{
    const row=topicCache.get(params.thread.accountId)!.find(topic=>topic.thread.topicId===params.thread.topicId)!;
    Object.assign(row,params.patch);if(params.patch.hidden===true)row.closed=true;return row;
  }),
  pinChatTopic:params=>topicMutation({method:"pinChatTopic",params},()=>{
    const row=topicCache.get(params.thread.accountId)!.find(topic=>topic.thread.topicId===params.thread.topicId)!;row.pinned=params.pinned;return row;
  }),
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
    const rows=params.source==="cache"?topicCache.get(params.thread.accountId)!:topicManagementEnabled
      ?topicCache.get(params.thread.accountId)!.filter(row=>/^[1-9]\d*$/.test(row.thread.topicId!)).slice().sort((left,right)=>Number(right.pinned)-Number(left.pinned)||Number(left.thread.topicId)-Number(right.thread.topicId))
      :[topic(params.thread.accountId,"forum-remote",params.thread.accountId+" Remote <topic>")];
    const items=rows.slice(index,index+1),nextCursor=index+1<rows.length?JSON.stringify([params.thread,params.source,index+1]):null;
    const result:TopicPage={thread:structuredClone(params.thread),source:params.source,items:structuredClone(items),nextCursor,actionContext:null};
    if(mode==="hold")await new Promise<void>(resolve=>{releaseTopics=resolve;});
    if(mode==="error")throw {code:"unavailable",message:"sensitive topic fixture"};
    if(mode==="foreign")return {...result,source:params.source==="cache"?"remote":"cache"};
    if(mode==="empty")return {...result,items:[],nextCursor:null};
    if(params.source==="remote"){
      const cached=topicCache.get(params.thread.accountId)!;
      for(const item of items)if(!cached.some(row=>row.thread.topicId===item.thread.topicId))cached.push(structuredClone(item));
      publishTopics(params.thread.accountId); // Actual commit notification precedes remote response.
      if(topicManagementEnabled&&topicProofsEnabled){
        const proof="topic-proof-"+(++topicProofCounter);
        topicProofs.set(proof,{parent:structuredClone(params.thread),epoch:topicRunEpoch.get(params.thread.accountId)??0,
          issued:new Map(items.map(item=>[item.thread.topicId!,cached.find(row=>row.thread.topicId===item.thread.topicId)!]))});
        result.actionContext=proof;
      }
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
    const adminList=await groupMemberAdmin.list(params);if(adminList)return adminList;
    const banList=groupMemberBan.list(params);if(banList)return banList;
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
    const result:MediaSearchPage=previewNavigationEnabled?{...navigationPreviewPage(params.thread),kind:params.kind,query:params.query}:{thread:structuredClone(params.thread),kind:params.kind,query:params.query,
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
  ...scheduled.operations,
  listPinnedMessages: async params => {
    pinnedCalls.push(structuredClone({method:"listPinnedMessages",params}));
    const mode=nextPinned;nextPinned="normal";
    const page=previewNavigationEnabled?navigationPreviewPage(params.thread):pinnedPage(params.thread,params.cursor);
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
  refreshChatFlags: unused, setChatFlag: unused, setChatAutoDelete: unused,
  refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  startMediaDownload: unused, cancelMediaJob: unused,
  startMediaSave: async params => {
    galleryActionCalls.push(structuredClone({ method: "startMediaSave", params }));
    if (!galleryActionsEnabled || viewerSources.size || params.sessionId !== gallerySaveSession
      || !cachedRows(params.thread).some(row => row.messageId === params.messageId && row.topicId === params.thread.topicId
        && (!params.attachmentId || row.attachments?.some(member => member.attachmentId === params.attachmentId)))) throw { code: "conflict" };
    const job: MediaJob = { ...structuredClone(params), id: "gallery-save-" + (gallerySaveJobs.length + 1), kind: "save",
      state: "choosing", cancelRequested: false, doneBytes: null, totalBytes: null, error: null };
    gallerySaveJobs.push(job);
    return structuredClone(job);
  },
  listMediaJobs: async params => {
    if (!galleryActionsEnabled) return { sessionId: "fixture-session", jobs: [], nextCursor: null, remainingRequestKeys: 4096 };
    galleryActionCalls.push(structuredClone({ method: "listMediaJobs", params }));
    return { sessionId: gallerySaveSession, jobs: gallerySaveJobs.filter(job =>
      JSON.stringify(job.thread) === JSON.stringify(params.thread) && (params.requestKey === null || job.requestKey === params.requestKey)),
      nextCursor: null, remainingRequestKeys: 4096 - gallerySaveJobs.length };
  },
  votePoll: unused, closePoll: unused, refreshPoll: unused,
  subscribe: async listener => {
    const mode=subscriptionMode;
    if(mode === "hold") await new Promise<void>((resolve,reject)=>{heldSubscriptions.push({resolve,reject});});
    if(mode === "error") throw Error("sensitive subscription fixture");
    listeners.add(listener); return () => { listeners.delete(listener); };
  },
  inventory: async () => {++pinnedIsolationInventoryReads;const value=structuredClone({ composerAccess: { chooseFile: false }, mediaAccess: { saveCopy: galleryActionsEnabled }, plugins: [plugin], accounts:accountsVisible?accounts:[] });
    if(conversationReadEnabled){
      value.plugins[0].pluginId="telegram";
      Object.assign(value.plugins[0].capabilities!, { read_receipts: true, "chat.get": true, "chat.flags": true, "chat.mark_unread": true });
      value.accounts.forEach(account=>{account.pluginId="telegram";});
    }
    if(stickerPreviewsEnabled)thumbnailInventories.add(value.plugins[0]);return value;},
  listChats: async ({ accountId }) => {
    ++pinnedIsolationChatReads;
    const rows=await joining.listRows(accountId,await creation.listRows(accountId,foldersEnabled?folderRows(accountId):[chat(accountId)]));
    if(holdReadChatSummary&&accountId==="Alpha") {
      holdReadChatSummary=false;
      await new Promise<void>(resolve=>{releaseReadChatSummary=resolve;});
    }
    return rows;
  },
  history: async params => {
    const {thread}=params;
    if(cachedSearchEnabled)cachedHistoryCalls.push(structuredClone({method:"history",params}));
    if (!historyAvailable) throw { code: "unavailable" };
    if(forums.has(thread.accountId)) {
      topicHistoryCalls.push(structuredClone(thread));
      if(thread.topicId!==null&&!topicCache.get(thread.accountId)?.some(row=>row.thread.topicId===thread.topicId))throw {code:"not_found"};
    }
    const rows = cachedSearchEnabled || forums.has(thread.accountId) ? cachedRows(thread) : records.get(thread.accountId)!;
    const page: HistoryPage = cachedSearchEnabled ? actualHistory(thread, rows.slice(-params.limit))
      : { items: structuredClone(rows).map(message => ({ kind: "message" as const, message })), moreOlder: false, moreNewer: false,
        ownerContext:historyOwner(thread.accountId) };
    if(readHistoryShape && JSON.stringify(thread)===JSON.stringify(readHistoryShape.thread)) {
      const marker={kind:"gap" as const,gapId:"9"};
      if(readHistoryShape.shape==="earlierGap")page.items.unshift(marker);
      if(readHistoryShape.shape==="tailGap")page.items.push(marker);
      if(readHistoryShape.shape==="targeted")page.target=rows.at(-1)?.messageId??null;
    }
    if(conversationReadEnabled && (params.window.kind==="latest"||params.window.kind==="refresh")) {
      const row=[...rows].reverse().find(item=>item.direction==="in"&&!item.deleted&&item.topicId===thread.topicId);
      if(row&&page.ownerContext) {
        page.readSelection={messageId:row.messageId,rowKey:row.rowKey,ownerContext:{...page.ownerContext,
          contextToken:(++readProofSerial).toString(16).padStart(32,"0")}};
        conversationReadProofs.set(JSON.stringify(thread),page.readSelection);
      }
    }
    // Cached search remains enabled when the media checks run in the full suite.
    // Both projection modes must reach the same held History reply checkpoint.
    const hold = heldViewerHistory;
    if (hold && !hold.release && hold.thread.accountId === thread.accountId && hold.thread.chatId === thread.chatId && hold.thread.topicId === thread.topicId) await new Promise<void>(resolve => { hold.release = resolve; });
    return page;
  },
  listOutbox: async ({thread}) => structuredClone(crowdedOutbox.filter(item => JSON.stringify(item.thread) === JSON.stringify(thread))),
  editText: params => mutate({ method: "editText", params }, () => {
    const message = target(params.thread, params.messageId); message.text = params.text; message.entities = params.entities; message.edited = true;
  }),
  deleteMessages: async params => {
    if (galleryActionsEnabled && params.messageIds.some(id => id.startsWith("viewer-"))) {
      galleryActionCalls.push(structuredClone({ method: "deleteMessages", params }));
      if (viewerSources.size || params.messageIds.length !== 1) throw { code: "conflict" };
      target(params.thread, params.messageIds[0]).deleted = true;
      publish(params.thread.accountId);
      return null;
    }
    return mutate({ method: "deleteMessages", params }, () => {
      params.messageIds.forEach(id => target(params.thread, id));
      records.set(params.thread.accountId, records.get(params.thread.accountId)!.filter(row => !params.messageIds.includes(row.messageId)));
    });
  },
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
  search:async params=>{
    cachedSearchCalls.push(structuredClone({method:"search",params}));const mode=nextCachedSearch;nextCachedSearch="normal";
    if(!cachedSearchEnabled||!Object.hasOwn(params,"context")||params.limit!==32)throw {code:"invalid_request"};
    const token=params.context===null?"search-session-"+(++searchCounter):params.context!;
    if(params.context===null){if(params.offset!==0)throw {code:"invalid_request"};searchContexts.set(token,{thread:structuredClone(params.thread),query:params.query,
      zone:params.utcOffsetMinutes,offset:0,generation:searchGenerations.get(params.thread.accountId)??0,targets:new Map()});}
    const context=searchContexts.get(token);
    if(!context||JSON.stringify(context.thread)!==JSON.stringify(params.thread)||context.query!==params.query||context.zone!==params.utcOffsetMinutes
      ||context.offset!==params.offset||context.generation!==(searchGenerations.get(params.thread.accountId)??0))throw {code:"conflict"};
    const rows=params.query==="missing"?[]:cachedRows(params.thread).filter(row=>row.messageId.startsWith("cached-")).slice().reverse();
    const selected=rows.slice(params.offset,params.offset+32);
    for(const row of selected)context.targets.set(row.messageId,row.rowKey);
    const result:SearchPage={hits:selected.map(row=>{const snippet="Saved hit "+row.messageId+" 😀 <script>"+(params.query.includes("long")?" Long observed snippet with literal <content>".repeat(16):"");return {
      thread:{...params.thread,topicId:row.topicId},messageId:row.messageId,sentAt:row.sentAt,snippet,snippetHighlights:[{offset:snippet.indexOf("😀"),length:2}]};}),
      nextOffset:params.offset+32<rows.length&&params.offset<224?params.offset+32:null,context:token,invalidFilters:params.query.includes("before:bad")?["before:bad"]:[]};
    context.offset=params.offset+32;
    if(mode==="hold")await new Promise<void>(resolve=>{releaseCachedSearch=resolve;});
    if(mode==="error")throw {code:"unavailable",message:"private search transport"};
    if(mode==="foreign"&&result.hits[0])result.hits[0].thread.accountId="foreign";
    if(mode==="malformed"&&result.hits[0])result.hits[0].snippetHighlights=[{offset:result.hits[0].snippet.indexOf("😀")+1,length:1}];
    if(mode==="missingContext")delete result.context;
    return result;
  },
  openCachedMessage:async params=>{
    cachedOpenCalls.push(structuredClone({method:"openCachedMessage",params}));const mode=nextCachedOpen;nextCachedOpen="normal";
    const context=params.context?(searchContexts.get(params.context)??previewContexts.get(params.context)):undefined;
    const row=cachedRows(params.thread).find(item=>item.messageId===params.messageId);
    if(!row||params.context&&(!context||JSON.stringify(context.thread)!==JSON.stringify(params.thread)
      ||context.generation!==(searchGenerations.get(params.thread.accountId)??0)||context.targets.get(params.messageId)!==row.rowKey))throw {code:"conflict"};
    const rows=cachedRows(params.thread),index=rows.findIndex(item=>item.rowKey===row.rowKey);
    const result=actualHistory(params.thread,rows.slice(Math.max(0,index-20),index+21),params.messageId);
    if(mode==="hold"||mode==="holdError")await new Promise<void>(resolve=>{releaseCachedOpen=resolve;});
    if(context&&context.generation!==(searchGenerations.get(params.thread.accountId)??0)||!cachedRows(params.thread).some(item=>item.messageId===params.messageId&&item.rowKey===row.rowKey))throw {code:"conflict"};
    if(mode==="error"||mode==="holdError")throw {code:"not_found",message:"private exact target"};
    if(mode==="missing")return {...result,items:result.items.filter(item=>item.kind!=="message"||item.message.messageId!==params.messageId)};
    if(mode==="malformed")return {...result,ownerContext:null};
    return result;
  },
  fillGap: unused, cancelOutbox: unused, retryOutbox: unused, addAccount: unused,
  getSettings: unused, saveSettings: unused, getAuthStep: unused, beginAuth: unused, submitAuth: unused, cancelAuth: unused,
};
const clearReset=clearHistoryResetFixture(client,listeners);
Object.assign(window, { actionFixture: {
  savedGifs: {enable: (enabled:boolean) => savedGifs.enable(enabled, client), nextList:savedGifs.nextList, hold:savedGifs.hold,
    release:savedGifs.release, state:savedGifs.state},
  ...clearReset,
  ...scheduled.controls,
  enableConversationRead(){
    conversationReadEnabled=true;
    client.getGhostMode=async()=>({enabled:readGhost,limitedPlatforms:[],deliveryIncomplete:false});
    client.setGhostMode=async({enabled})=>{
      readGhost=enabled;listeners.forEach(listener=>listener({kind:"ghostMode"}));
      return {enabled,limitedPlatforms:[],deliveryIncomplete:false};
    };
    client.refreshChatFlags=async({thread})=>({thread,sessionId:"read-fixture",contextToken:"unread-flag",pinned:null,archived:null,
      markedUnread:conversationUnreadMarks.has(thread.accountId),muted:null,muteUntil:null,muteState:"inherited",autoDeleteSeconds:null,
      canSetMute:false,canSetAutoDelete:false});
    client.setChatFlag=async({thread,sessionId,contextToken,flag,value})=>{
      if(thread.chatId!=="chat"||thread.topicId!==null||sessionId!=="read-fixture"||contextToken!=="unread-flag"||flag!=="markedUnread")throw {code:"conflict"};
      if(value)conversationUnreadMarks.add(thread.accountId);
      else conversationUnreadMarks.delete(thread.accountId);
      publish(thread.accountId);
      return null;
    };
    client.markConversationRead=async params=>{
      const request={method:"markConversationRead" as const,params:structuredClone(params)};
      conversationReadCalls.push(request);
      const {thread,selection}=params;
      const expected=conversationReadProofs.get(JSON.stringify(thread));
      if(JSON.stringify(expected)!==JSON.stringify(selection))throw {code:"conflict"};
      const mode=nextConversationRead;nextConversationRead="ack";
      if(mode==="hold")await new Promise<void>(resolve=>{releaseConversationRead=resolve;});
      if(mode==="stale")throw {code:"conflict"};
      if(!readGhost)nativeReadCalls.push(request);
      if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};
      setConversationUnreadCount(thread,0);
      if(thread.topicId===null)conversationUnreadMarks.delete(thread.accountId);
      ++readCompleted;publish(thread.accountId);
      return null;
    };
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  seedConversationRead(thread:ThreadKey){
    const index=++readSerial;
    const rows=records.get(thread.accountId)!;
    const message={rowKey:String(40000+index*2),messageId:"read-in-"+index,topicId:thread.topicId,direction:"in" as const,senderName:"Read receipt fixture",
      sentAt:String(40000+index*2),text:"Incoming receipt anchor "+index,entities:[],mediaKind:null,edited:false,deleted:false,delivery:null,replyTo:null};
    rows.push(message,{...message,rowKey:String(40001+index*2),messageId:"read-out-"+index,direction:"out",text:"Outgoing after receipt anchor "+index});
    setConversationUnreadCount(thread,1);
    publish(thread.accountId);
    return {messageId:message.messageId,rowKey:message.rowKey};
  },
  shapeConversationReadHistory(thread:ThreadKey,shape:NonNullable<typeof readHistoryShape>["shape"]|null){
    readHistoryShape=shape===null?null:{thread,shape};publish(thread.accountId);
  },
  nextConversationRead(mode:typeof nextConversationRead){nextConversationRead=mode;},
  pendingConversationRead:()=>!!releaseConversationRead,
  releaseConversationRead(){const resolve=releaseConversationRead;releaseConversationRead=undefined;resolve?.();},
  holdReadChatSummary(){holdReadChatSummary=true;},
  readChatSummaryHeld:()=>!!releaseReadChatSummary,
  releaseReadChatSummary(){const resolve=releaseReadChatSummary;releaseReadChatSummary=undefined;resolve?.();},
  conversationReadProof:(thread:ThreadKey)=>conversationReadProofs.get(JSON.stringify(thread)),
  conversationReadCalls:()=>conversationReadCalls,nativeReadCalls:()=>nativeReadCalls,completedConversationRead:()=>readCompleted,
  cachedViewer(enabled:boolean){viewerEnabled=enabled;
    if(enabled&&!viewerOriginal){viewerOriginal=new Map([...records].map(([id,rows])=>[id,structuredClone(rows)]));
      const originalRevoke=URL.revokeObjectURL;URL.revokeObjectURL=url=>{if([...document.querySelectorAll('img,audio,video')].some(element=>element.getAttribute('src')===url))++viewerUnsafeRevocations;originalRevoke.call(URL,url);};restoreViewerRevoke=()=>{URL.revokeObjectURL=originalRevoke;};
      for(const accountId of ["Alpha","Beta"]){
        const rows=records.get(accountId)!;
        for(const [index,id] of ["image","video","audio","album","spoiler","uncached"].entries()){
          const kind=id==="audio"?"voice":id==="video"?"video":"photo";
          const attachment={kind,name:"Literal <cached> "+id+".fixture",mime:kind==="voice"?"audio/wav":kind==="video"?"video/webm":"image/png",
            bytes:"100",width:null,height:null,durationSeconds:null,hasSpoiler:id==="spoiler"};
          rows.push({rowKey:String(20000+index),messageId:"viewer-"+id,topicId:"forum-remote",direction:"in",sentAt:String(2000+index),
            senderName:"Synthetic media sender",text:"Synthetic cached "+id+" caption",entities:[],
            mediaKind:id==="album"?null:kind,attachment:id==="album"?null:attachment,edited:false,deleted:false,delivery:null,replyTo:null,
            ...(id==="image"||id==="video"?{groupedId:"123"}:{}),
            ...(id==="album"?{attachments:[{...attachment,kind:"photo",attachmentId:"photo:4",name:"Nested cached photo.fixture"},
              {...attachment,kind:"video",attachmentId:"video:4",name:"Nested cached video.fixture",mime:"video/webm"}]}:{})});
        }
      }
      client.cachedMediaSource=async descriptor=>{
        const source=viewerSources.get(descriptor.sessionId);if(!source)throw {code:"not_found"};const mode=nextViewerSource;nextViewerSource="normal";++viewerSourceCalls;
        if(mode==="hold")await new Promise<void>(resolve=>{releaseViewerSource=resolve;});if(mode==="error")throw {code:"unavailable"};
        if(mode==="forged")return {url:"blob:https://untrusted.invalid/not-owned",dispose(){++forgedDisposals;}};
        if(mode==="badBody")return binaryMediaSource(descriptor,[1,2,3]);
        if(mode==="wrongLength")return blobMediaSource(descriptor,new Blob([new Uint8Array(1)],{type:descriptor.mime}));
        if(mode==="wrongMime")return blobMediaSource(descriptor,new Blob([source.blob],{type:"audio/mpeg"}));
        const resource=descriptor.kind==="image"?blobMediaSource(descriptor,source.blob):binaryMediaSource(descriptor,await source.blob.arrayBuffer());
        viewerResources.push({resource,descriptor:{...descriptor}});return resource;
      };
    }
    if(!enabled){delete client.cachedMediaSource;viewerOwnerTokens.clear();if(viewerOriginal){for(const [id,rows] of viewerOriginal)records.set(id,rows);viewerOriginal=null;}
      for(const value of viewerResources)disposeMediaResource(value.resource);viewerResources.length=0;viewerSources.clear();restoreViewerRevoke?.();restoreViewerRevoke=undefined;}
    publish("Alpha");publish("Beta");
  },
  seedViewerAudioPlaylist(thread:ThreadKey){
    for(const [index,id] of ["voice-first","music-first","voice-second","music-second","voice-spoiler","voice-after","voice-missing","voice-later"].entries()){
      const kind=id.startsWith("voice")?"voice":"music";
      records.get(thread.accountId)!.push({rowKey:String(30000+index),messageId:"viewer-"+id,topicId:thread.topicId,direction:"in",
        sentAt:String(3000+index),senderName:"Synthetic playlist sender",text:"Synthetic track "+id,entities:[],
        mediaKind:kind,attachment:{kind,name:"Synthetic audio "+id+".wav",mime:"audio/wav",bytes:"16044",width:null,height:null,
          durationSeconds:1,hasSpoiler:id==="voice-spoiler"}, edited:false,deleted:false,delivery:null,replyTo:null});
    }
    publish(thread.accountId);
  },
  viewerCalls:()=>viewerCalls,viewerCloses:()=>viewerCloses,viewerLive:()=>viewerSources.size,
  viewerResourceStats:()=>({created:viewerResources.length,disposed:viewerResources.filter(value=>!validMediaResource(value.resource,value.descriptor)).length,forgedDisposals,sourceCalls:viewerSourceCalls,unsafeRevocations:viewerUnsafeRevocations}),
  holdViewerHistory(thread: ThreadKey){heldViewerHistory={thread};},
  viewerHistoryHeld:()=>!!heldViewerHistory?.release,
  releaseViewerHistory(){heldViewerHistory?.release?.();heldViewerHistory=null;},
  viewerTargetSpoiler(accountId:string,id:string,value:boolean){
    const row=records.get(accountId)!.find(message=>message.messageId===id)!;
    row.attachment={...row.attachment!,hasSpoiler:value};
    publish(accountId);
  },
  galleryActions(enabled: boolean) {
    galleryActionsEnabled = enabled;
    if (enabled) plugin.capabilities!.forward = true;
    else {
      delete plugin.capabilities!.forward;
      gallerySaveJobs.length = 0;
      galleryForwardReview = null;
    }
    listeners.forEach(listener => listener({ kind: "inventory" }));
  },
  viewerChatInvalidated(thread: ThreadKey) {
    listeners.forEach(listener => listener({ kind: "chatInvalidated", accountId: thread.accountId, chatId: thread.chatId }));
  },
  galleryActionCalls: () => structuredClone(galleryActionCalls),
  holdViewerClose(){holdViewerClose=true;},releaseViewerClose(){holdViewerClose=false;releaseViewerClose?.();releaseViewerClose=undefined;},
  nextViewerSource(mode:typeof nextViewerSource){nextViewerSource=mode;},releaseViewerSource(){releaseViewerSource?.();releaseViewerSource=undefined;},
  nextViewer(mode:typeof nextViewer){nextViewer=mode;},releaseViewer(){releaseViewer?.();releaseViewer=undefined;},
  viewerTargetChanged(accountId:string,id:string,remove=false){const row=records.get(accountId)!.find(message=>message.messageId===id)!;
    if(remove)row.deleted=true;else row.attachment={...row.attachment!,name:"Changed literal <file>.fixture"};publish(accountId);},
  viewerUnrelated(accountId:string){const row=records.get(accountId)!.find(message=>message.messageId==="viewer-image")!;row.text="Unrelated text edit while media remains identical";row.edited=true;publish(accountId);},
  viewerReset(){listeners.forEach(listener=>listener({kind:"reset"}));},
  viewerAudioChange(change: CoreChange){listeners.forEach(listener=>listener(change));},
  viewerReplaceOwner(accountId:string,restore=false){if(restore)viewerOwnerTokens.delete(accountId);else viewerOwnerTokens.set(accountId,(65536+(++viewerOwnerSerial)).toString(16).padStart(32,"0"));publish(accountId);},
  userControls(enabled:boolean){userControlsEnabled=enabled;userContexts.clear();controlsProfileMode="normal";
    if(enabled&&!originalUserCapabilities){originalUserCapabilities={};for(const key of ["profile","contacts.info","common_chats","blocked"]){originalUserCapabilities[key]=plugin.capabilities![key];plugin.capabilities![key]=true;}}
    if(!enabled&&originalUserCapabilities){for(const [key,value] of Object.entries(originalUserCapabilities)){if(value===undefined)delete plugin.capabilities![key];else plugin.capabilities![key]=value;}originalUserCapabilities=null;}
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  contactManagement(enabled:boolean){
    contactManagementEnabled=enabled;contactContexts.clear();phoneDeadlines.clear();
    if(enabled&&!originalContactCapabilities){originalContactCapabilities={};originalContactUserControls=userControlsEnabled;userControlsEnabled=true;
      for(const key of ["lookup.username","lookup.phone","contacts.edit","contacts.info","profile","common_chats","blocked"]){originalContactCapabilities[key]=plugin.capabilities![key];plugin.capabilities![key]=true;}}
    if(!enabled&&originalContactCapabilities){for(const [key,value] of Object.entries(originalContactCapabilities)){if(value===undefined)delete plugin.capabilities![key];else plugin.capabilities![key]=value;}
      originalContactCapabilities=null;userControlsEnabled=originalContactUserControls;contactState.clear();}
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  lookupCalls:()=>lookupCalls,contactCalls:()=>contactCalls,
  nextLookup(mode:typeof nextLookup){nextLookup=mode;},releaseLookup(){releaseLookup?.();releaseLookup=undefined;},
  nextContactWrite(mode:typeof nextContactWrite){nextContactWrite=mode;},releaseContactWrite(){releaseContactWrite?.();releaseContactWrite=undefined;},
  resetPhoneWindow(){phoneDeadlines.clear();},
  discoveryReads(enabled:boolean){discoveryEnabled=enabled;botReadProofs.clear();replyReadProofs.clear();botLookupMode="normal";
    if(enabled&&!originalDiscoveryCapabilities){originalDiscoveryCapabilities={};for(const key of ["bots.commands","replies.list","contacts.info","profile","lookup.username"]){originalDiscoveryCapabilities[key]=plugin.capabilities![key];plugin.capabilities![key]=true;}}
    if(!enabled&&originalDiscoveryCapabilities){for(const [key,value] of Object.entries(originalDiscoveryCapabilities)){if(value===undefined)delete plugin.capabilities![key];else plugin.capabilities![key]=value;}originalDiscoveryCapabilities=null;}
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  botCommandCalls:()=>botCommandCalls,messageReplyCalls:()=>messageReplyCalls,
  nextCommandRead(mode:typeof nextCommandRead){nextCommandRead=mode;},releaseCommandRead(){releaseCommandRead?.();releaseCommandRead=undefined;},
  nextReplyRead(mode:typeof nextReplyRead){nextReplyRead=mode;},releaseReplyRead(){releaseReplyRead?.();releaseReplyRead=undefined;},
  botLookupMode(mode:typeof botLookupMode){botLookupMode=mode;},
  messageExtras(enabled:boolean){messageExtrasEnabled=enabled;
    if(enabled&&!originalExtrasCapabilities){originalExtrasCapabilities={};for(const key of ["seen_by","translate"]){originalExtrasCapabilities[key]=plugin.capabilities![key];plugin.capabilities![key]=true;}}
    if(!enabled&&originalExtrasCapabilities){for(const [key,value] of Object.entries(originalExtrasCapabilities)){if(value===undefined)delete plugin.capabilities![key];else plugin.capabilities![key]=value;}originalExtrasCapabilities=null;}
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  messageReaderCalls:()=>messageReaderCalls,translationCalls:()=>translationCalls,
  ...manualFolders.controls,
  ...groupMetadata.controls,
  ...groupMemberBan.controls,
  ...groupMemberAdmin.controls,
  ...groupJoinRequests.controls,
  memberAdminHistory(){return groupActionLedger(client).history.map(receipt=>({id:receipt.id,field:receipt.field,phase:receipt.phase}));},
  memberAdminCapacity(full:boolean){const ledger=groupActionLedger(client);if(!full){for(const receipt of ledger.history)if(receipt.targetLabel==="Capacity fixture")receipt.phase="refused";ledger.notify();return;}
    // Seed ten families; earlier unresolved families remain in the shared ledger.
    for(let index=0;index<64;++index){const common={thread:{accountId:"capacity-account",chatId:"capacity-group",topicId:null},targetLabel:"Capacity fixture",phase:"unknown" as const,notice:""};switch(index%10){case 0:ledger.admit({...common,field:"title",value:"Title"});break;case 1:ledger.admit({...common,field:"slowMode",seconds:5});break;case 2:ledger.admit({...common,field:"inviteLink",operation:"reuse"});break;case 3:ledger.admit({...common,field:"permissions",permissions:{change_info:false}});break;case 4:ledger.admit({...common,field:"memberInvite",operation:"addMember",accountLabel:"Account",userLabel:"Person"});break;case 5:ledger.admit({...common,field:"memberBan",operation:"unban",accountLabel:"Account",userLabel:"Person",permanentMeaning:true});break;case 6:ledger.admit({...common,field:"memberAdmin",operation:"promote",accountLabel:"Account",userLabel:"Person",before:null,after:emptyAdminRights(),beforeBaseAccess:false,afterBaseAccess:true,rank:null});break;case 7:ledger.admit({...common,field:"joinRequest",operation:"decline",accountLabel:"Account",userLabel:"Person",meaning:"dismissRequest"});break;case 8:ledger.admitCreation({accountId:"capacity-account",accountLabel:"Account",targetLabel:"Capacity fixture",userLabel:"Person",phase:"unknown",notice:""});break;default:ledger.admit({...common,field:"photo",operation:"remove",accountLabel:"Account"});}}ledger.notify();
  },
  ...groupMemberInvite.controls,
  ...groupPermissions.controls,
  ...groupInviteLink.controls,
  ...creation.controls,
  ...joining.controls,
  groupJoinHistory(){return groupActionLedger(client).joiningReceipts.map(row=>({...row}));},
  groupCreateHistory(){return groupActionLedger(client).creationReceipts.map(row=>({...row}));},
  ...groupPhoto.controls,
  ...historyClear.controls,
  clearHistoryTarget(enabled:boolean){if(enabled){clearOriginalScope=chatScopes.get("Alpha");clearOriginalForum=forums.has("Alpha");chatScopes.set("Alpha",{kind:"private",topicId:null});forums.delete("Alpha");}else{if(clearOriginalScope)chatScopes.set("Alpha",clearOriginalScope);else chatScopes.delete("Alpha");if(clearOriginalForum)forums.add("Alpha");}publish("Alpha");},
  ...photoUpload.controls,
  groupPhotoAccountLabel(value:string){accounts[0].label=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
  ...groupSlowMode.controls,
  folders(enabled:boolean){manualCachedTitle=null;foldersEnabled=enabled;folderDefault=true;folderExplicit=true;++folderRevision;folderContexts.clear();
    if(enabled&&!originalFolderCapabilities){originalFolderCapabilities={};for(const key of ["folders","folders.matching"]){originalFolderCapabilities[key]=plugin.capabilities![key];plugin.capabilities![key]=true;}}
    if(!enabled&&originalFolderCapabilities){for(const [key,value] of Object.entries(originalFolderCapabilities)){if(value===undefined)delete plugin.capabilities![key];else plugin.capabilities![key]=value;}originalFolderCapabilities=null;}
    listeners.forEach(listener=>listener({kind:"inventory"}));publish("Alpha");publish("Beta");},
  folderObjectCapabilities(){plugin.capabilities!.folders={};plugin.capabilities!["folders.matching"]={};listeners.forEach(listener=>listener({kind:"inventory"}));},
  folderCacheCalls:()=>folderCacheCalls,folderMemberCalls:()=>folderMemberCalls,folderRefreshCalls:()=>folderRefreshCalls,
  nextFolderMembers(mode:typeof nextFolderMembers){nextFolderMembers=mode;},releaseFolderMembers(){releaseFolderMembers?.();releaseFolderMembers=undefined;},
  nextFolderRefresh(mode:typeof nextFolderRefresh){nextFolderRefresh=mode;},releaseFolderRefresh(){releaseFolderRefresh?.();releaseFolderRefresh=undefined;},
  folderCacheChanged(accountId:string){publishFolders(accountId);},
  packSearch(enabled:boolean){if(enabled&&!packSearchEnabled)originalSearchCapability=plugin.capabilities!["stickers.search"];packSearchEnabled=enabled;
    if(enabled)plugin.capabilities!["stickers.search"]=true;else if(originalSearchCapability===undefined)delete plugin.capabilities!["stickers.search"];else plugin.capabilities!["stickers.search"]=originalSearchCapability;listeners.forEach(listener=>listener({kind:"inventory"}));},
  packSearchCalls:()=>packSearchCalls,nextPackSearch(mode:typeof nextPackSearch){nextPackSearch=mode;},releasePackSearch(){releasePackSearch?.();releasePackSearch=undefined;},
  packManagement(enabled:boolean){if(enabled&&!packManagementEnabled)originalManageCapability=plugin.capabilities!["stickers.manage"];packManagementEnabled=enabled;
    if(enabled)plugin.capabilities!["stickers.manage"]=true;else{if(originalManageCapability===undefined)delete plugin.capabilities!["stickers.manage"];else plugin.capabilities!["stickers.manage"]=originalManageCapability;associatedContexts.clear();managementContexts.clear();packInstallation.clear();}listeners.forEach(listener=>listener({kind:"inventory"}));},
  associatedPackTitle(value:string){associatedPackTitle=value;},
  associatedPackCalls:()=>associatedPackCalls,packManagementCalls:()=>packManagementCalls,packManagementStats:()=>({associatedNativeReads,writesWithAttachedImage:packWritesWithAttachedImage}),
  nextAssociated(mode:typeof nextAssociated){nextAssociated=mode;},releaseAssociated(){releaseAssociated?.();releaseAssociated=undefined;},
  nextPackManagement(mode:typeof nextPackManagement){nextPackManagement=mode;},releasePackManagement(){releasePackManagement?.();releasePackManagement=undefined;},
  stickerPacks(enabled:boolean){packsEnabled=enabled;if(!enabled){packContexts.clear();coldStickerRows.clear();pastCursors.clear();++pastGeneration;}},
  installedPackCalls:()=>installedPackCalls,packDetailCalls:()=>packDetailCalls,pastStickerCalls:()=>pastStickerCalls,
  nextPackList(mode:typeof nextPackList){nextPackList=mode;},releasePackList(){releasePackList?.();releasePackList=undefined;},
  nextPackDetail(mode:typeof nextPackDetail){nextPackDetail=mode;},releasePackDetail(){releasePackDetail?.();releasePackDetail=undefined;},
  nextPastSticker(mode:typeof nextPastSticker){nextPastSticker=mode;},releasePastSticker(){releasePastSticker?.();releasePastSticker=undefined;},
  newColdSticker(accountId:string){coldRows(accountId).push({sendId:"e".repeat(32),thread:{accountId,chatId:"cold-new",topicId:null},destinationTitle:"New cold admission <literal>",status:"refused",messageId:null,errorCode:"conflict",createdAt:"0",updatedAt:"0"});},
  coldAccountAvailable(accountId:string,enabled:boolean){const row=accounts.find(row=>row.accountId===accountId)!;row.enabled=enabled;row.phase=enabled?"running":"stopped";row.state=enabled?"connected":"disconnected";listeners.forEach(listener=>listener({kind:"inventory"}));},
  stickerChoices(enabled:boolean){stickerChoicesEnabled=enabled;
    if(enabled&&!originalStickerCapabilities){originalStickerCapabilities={};for(const key of ["stickers","stickers.favorites"]){originalStickerCapabilities[key]=plugin.capabilities![key];plugin.capabilities![key]=true;}}
    if(!enabled&&originalStickerCapabilities){for(const [key,value] of Object.entries(originalStickerCapabilities)){if(value===undefined)delete plugin.capabilities![key];else plugin.capabilities![key]=value;}originalStickerCapabilities=null;stickerContexts.clear();stickerEpochs.clear();favoriteDocuments.clear();}
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  stickerSending(enabled:boolean){if(enabled&&!stickerSendingEnabled)originalStickerSendCapability=plugin.capabilities!["stickers.send"];stickerSendingEnabled=enabled;
    if(enabled)plugin.capabilities!["stickers.send"]=true;else{if(originalStickerSendCapability===undefined)delete plugin.capabilities!["stickers.send"];else plugin.capabilities!["stickers.send"]=originalStickerSendCapability;stickerSendProofs.clear();stickerJournal.clear();for(const [accountId,rows] of records)records.set(accountId,rows.filter(row=>!stickerMessageIds.has(JSON.stringify([accountId,row.messageId]))));stickerMessageIds.clear();}
    listeners.forEach(listener=>listener({kind:"inventory"}));},
  stickerSendIdentities:(accountId:string)=>structuredClone(stickerSends(client).snapshot(accountId).records.map(record=>record.intent)),
  composerDraft:(thread:ThreadKey)=>structuredClone(draftFor(client,thread).snapshot()),
  stickerSendCalls:()=>stickerSendCalls,stickerReceiptCalls:()=>stickerReceiptCalls,stickerFrameCount:()=>stickerFrames,
  stickerResultCount:()=>stickerMessageIds.size,
  nextStickerSend(mode:typeof nextStickerSend){nextStickerSend=mode;},releaseStickerSend(){releaseStickerSend?.();releaseStickerSend=undefined;},
  nextStickerReceipt(mode:typeof nextStickerReceipt){nextStickerReceipt=mode;},releaseStickerReceipt(){releaseStickerReceipt?.();releaseStickerReceipt=undefined;},
  expireStickerSendProofs(){stickerSendProofs.clear();},
  stickerSendReply(thread:ThreadKey,restore=false){if(restore){restoreStickerReply?.();restoreStickerReply=null;return;}const entry=draftFor(client,thread),original=structuredClone(entry.snapshot().reply);restoreStickerReply=()=>entry.update({reply:original});entry.update({reply:null});},
  stickerPreviews(enabled:boolean){stickerPreviewsEnabled=enabled;thumbnailContexts.clear();thumbnailInventories.clear();
    if(enabled){const revoke=URL.revokeObjectURL;URL.revokeObjectURL=url=>{if([...document.querySelectorAll('img,audio,video')].some(element=>element.getAttribute('src')===url))++thumbnailUnsafeRevocations;revoke.call(URL,url);};restoreThumbnailRevoke=()=>{URL.revokeObjectURL=revoke;};
      client.cachedMediaSource=async descriptor=>{++thumbnailSourceCalls;const source=viewerSources.get(descriptor.sessionId);if(!source)throw {code:"not_found"};const mode=nextThumbnailSource;nextThumbnailSource="normal";
        if(mode==="hold")await new Promise<void>(resolve=>{releaseThumbnailSource=resolve;});if(mode==="forged")return {url:"https://untrusted.invalid/image",dispose(){throw Error("Untrusted dispose must never run");}};
        const resource=blobMediaSource(descriptor,source.blob);thumbnailResources.push({resource,descriptor:{...descriptor}});return resource;};
    }else{delete client.cachedMediaSource;for(const value of thumbnailResources)disposeMediaResource(value.resource);thumbnailResources.length=0;viewerSources.clear();restoreThumbnailRevoke?.();restoreThumbnailRevoke=undefined;}
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  stickerVideos(enabled:boolean){stickerVideosEnabled=enabled;clipContexts.clear();listeners.forEach(listener=>listener({kind:"inventory"}));},
  clipCalls:()=>clipCalls,nextClip(mode:typeof nextClip){nextClip=mode;},releaseClip(){releaseClip?.();releaseClip=undefined;},
  thumbnailCalls:()=>thumbnailCalls,thumbnailStats:()=>({live:viewerSources.size,created:thumbnailResources.length,disposed:thumbnailResources.filter(value=>!validMediaResource(value.resource,value.descriptor)).length,sourceCalls:thumbnailSourceCalls,unsafeRevocations:thumbnailUnsafeRevocations,writesWithAttachedImage:thumbnailWritesWithAttachedImage}),
  nextThumbnail(mode:typeof nextThumbnail){nextThumbnail=mode;},releaseThumbnail(){releaseThumbnail?.();releaseThumbnail=undefined;},
  nextThumbnailSource(mode:typeof nextThumbnailSource){nextThumbnailSource=mode;},releaseThumbnailSource(){releaseThumbnailSource?.();releaseThumbnailSource=undefined;},
  expireThumbnailProofs(){thumbnailContexts.clear();},
  thumbnailPropsCapability(enabled:boolean){
    // Deliberately update actual retained React props without an inventory event.
    // An unrelated preference snapshot rerenders Application, exposing the same
    // component's true→false→true capability lifecycle rather than hard-event reset.
    plugin.capabilities!.stickers=enabled;for(const observed of thumbnailInventories)observed.capabilities!.stickers=enabled;
    appPreferences={...appPreferences,revision:String(BigInt(appPreferences.revision)+1n)};publishPreferences();
  },
  stickerListCalls:()=>stickerListCalls,stickerFavoriteCalls:()=>stickerFavoriteCalls,
  nextStickerList(mode:StickerListMode){nextStickerList=mode;},nextStickerWrite(mode:typeof nextStickerWrite){nextStickerWrite=mode;},
  releaseStickerList(){releaseStickerList?.();releaseStickerList=undefined;},releaseStickerWrite(){releaseStickerWrite?.();releaseStickerWrite=undefined;},
  revokeStickerProof(accountId:string){stickerEpochs.set(accountId,(stickerEpochs.get(accountId)??0)+1);},
  nextReaderRead(mode:ExtrasMode){nextReaderRead=mode;},nextTranslationRead(mode:ExtrasMode){nextTranslationRead=mode;},
  releaseReaderRead(){releaseReaderRead?.();releaseReaderRead=undefined;},releaseTranslationRead(){releaseTranslationRead?.();releaseTranslationRead=undefined;},
  extraSourceEdit(accountId:string,messageId:string,restore=false){const row=records.get(accountId)!.find(row=>row.messageId===messageId)!;const key=JSON.stringify([accountId,messageId]);
    if(restore){const previous=extraChangedRows.get(key);if(previous)Object.assign(row,previous);extraChangedRows.delete(key);}
    else{if(!extraChangedRows.has(key))extraChangedRows.set(key,structuredClone(row));row.text="Changed observed source";row.edited=true;}publish(accountId);
  },
  accountSessions(enabled:boolean){
    if(enabled&&!accountSessionsEnabled){originalSessionsCapability=plugin.capabilities!.sessions;plugin.capabilities!.sessions=true;}
    accountSessionsEnabled=enabled;if(!enabled){if(originalSessionsCapability===undefined)delete plugin.capabilities!.sessions;else plugin.capabilities!.sessions=originalSessionsCapability;sessionRows.clear();sessionContexts.clear();sessionEpochs.clear();}
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  sessionListCalls:()=>sessionListCalls,sessionTerminationCalls:()=>sessionTerminationCalls,
  nextSessionList(mode:typeof nextSessionList){nextSessionList=mode;},releaseSessionList(){releaseSessionList?.();releaseSessionList=undefined;},
  nextSessionTermination(mode:typeof nextSessionTermination){nextSessionTermination=mode;},releaseSessionTermination(){releaseSessionTermination?.();releaseSessionTermination=undefined;},
  addSyntheticSession(accountId:string,id:string){storedSessions(accountId).push({...sessionRow(accountId,id),device:"Newly observed <device>"});},
  actualSessionIds(accountId:string){return storedSessions(accountId).map(row=>row.sessionId);},
  invalidateSessions(accountId:string){sessionEpochs.set(accountId,(sessionEpochs.get(accountId)??0)+1);publish(accountId);},
  userControlCalls:()=>userControlCalls,commonCalls:()=>commonCalls,blockedCalls:()=>blockedCalls,
  nextUserWrite(mode:typeof nextUserWrite){nextUserWrite=mode;},releaseUserWrite(){releaseUserWrite?.();releaseUserWrite=undefined;},
  nextCommon(mode:typeof nextCommon){nextCommon=mode;},releaseCommon(){releaseCommon?.();releaseCommon=undefined;},
  nextBlocked(mode:typeof nextBlocked){nextBlocked=mode;},releaseBlocked(){releaseBlocked?.();releaseBlocked=undefined;},
  controlsProfileMode(mode:typeof controlsProfileMode){controlsProfileMode=mode;},
  previewNavigation(enabled:boolean){
    previewNavigationEnabled=enabled;previewContexts.clear();
    const rows = records.get("Alpha")!;
    const index = rows.findIndex(row => row.messageId === "cached-396");
    if (enabled && index >= 0 && !rows[index].groupedId) {
      const attachment = {kind:"photo",name:null,mime:"image/jpeg",bytes:"21",width:32,height:24,durationSeconds:null,hasSpoiler:false};
      const member = {...rows[index],groupedId:"10001",mediaKind:"photo",attachment};
      rows.splice(index, 1, {...member, rowKey:"19996", messageId:"album-other", text:"Other album member"}, member);
      publish("Alpha");
    } else if (!enabled && index >= 0 && rows[index - 1]?.messageId === "album-other") {
      const {groupedId: _groupedId, ...member} = rows[index];
      rows.splice(index - 1, 2, {...member, mediaKind:null, attachment:null});
      publish("Alpha");
    }
    if(enabled&&!originalPreviewCapabilities){originalPreviewCapabilities={pins:plugin.capabilities!["pins.list"],media:plugin.capabilities!["media.search"]};plugin.capabilities!["pins.list"]=true;plugin.capabilities!["media.search"]=true;}
    if(!enabled&&originalPreviewCapabilities){
      if(originalPreviewCapabilities.pins===undefined)delete plugin.capabilities!["pins.list"];else plugin.capabilities!["pins.list"]=originalPreviewCapabilities.pins;
      if(originalPreviewCapabilities.media===undefined)delete plugin.capabilities!["media.search"];else plugin.capabilities!["media.search"]=originalPreviewCapabilities.media;
      originalPreviewCapabilities=null;
    }
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  nextPreviewProof(mode:typeof nextPreviewProof){nextPreviewProof=mode;},
  topicManagementCalls:()=>topicManagementCalls,topicProofCount:()=>topicProofCounter,
  nextTopicMutation(mode:typeof nextTopicMutation){nextTopicMutation=mode;},releaseTopicMutation(){releaseTopicMutation?.();releaseTopicMutation=undefined;},
  topicProofsEnabled(value:boolean){topicProofsEnabled=value;},
  revokeTopicRun(accountId:string){topicRunEpoch.set(accountId,(topicRunEpoch.get(accountId)??0)+1);publish(accountId);},
  managedTopics(accountId:string){return structuredClone(topicCache.get(accountId)!.filter(row=>/^[1-9]\d*$/.test(row.thread.topicId!)));},
  enableTopicManagement(){
    if(topicManagementEnabled)return;topicManagementEnabled=true;
    for(const accountId of ["Alpha","Beta"]){
      const general=topic(accountId,"1",accountId+" General");general.isGeneral=true;
      topicCache.get(accountId)!.push(general,topic(accountId,"20",accountId+" Existing managed topic"));
    }
    plugin.capabilities!["topics.manage"]=true;plugin.capabilities!["topics.pin"]=true;
    listeners.forEach(listener=>listener({kind:"inventory"}));
  },
  seedManagedMessage(accountId:string,id:string){
    if(!topicCache.get(accountId)!.some(row=>row.thread.topicId===id))throw Error("No actual cached topic for history seed");
    records.get(accountId)!.push({rowKey:String(20000+Number(id)),messageId:"managed-message-"+id,topicId:id,direction:"in",sentAt:"1000",
      senderName:"Managed topic sender",text:"Observed cached message for new topic",entities:[],mediaKind:null,edited:false,deleted:false,delivery:null,replyTo:null});
    publishTopics(accountId);
  },
  crowdedComposer(thread:ThreadKey,enabled:boolean){
    if(!enabled){restoreCrowdedComposer?.();return;}
    if(restoreCrowdedComposer)throw Error("Crowded composer fixture already active");
    const entry=draftFor(client,thread),original=structuredClone(entry.snapshot()),outbox=structuredClone(crowdedOutbox);
    const message=cachedRows(thread).find(row=>row.topicId===thread.topicId&&!row.deleted&&!row.messageId.startsWith("local:"))!;
    const reply=replySelection(thread,message,actualHistory(thread,[message]).ownerContext);
    if(!reply)throw Error("Expected an actual cached reply source");
    restoreCrowdedComposer=()=>{entry.update(original);crowdedOutbox=outbox;restoreCrowdedComposer=null;publish(thread.accountId);};
    crowdedOutbox=Array.from({length:12},(_,index)=>({thread:structuredClone(thread),id:"crowded-file-"+index,kind:"sendFile" as const,state:"failed" as const,
      doneBytes:"4",totalBytes:"8",outcomeUnknown:true,echoRowKey:null,nextAttemptAt:null}));
    entry.update({text:Array.from({length:32},(_,index)=>"Long preserved draft line "+index+" <literal> 😀").join("\n"),reply,
      uncertain:"review",pending:false,error:null,outboxPhase:null});publish(thread.accountId);
  },
  cachedSearchCalls:()=>cachedSearchCalls,cachedOpenCalls:()=>cachedOpenCalls,cachedHistoryCalls:()=>cachedHistoryCalls,
  cachedHistoryTail:(thread:ThreadKey)=>cachedRows(thread).at(-1)?.messageId??null,
  nextCachedSearch(mode:typeof nextCachedSearch){nextCachedSearch=mode;},releaseCachedSearch(){releaseCachedSearch?.();releaseCachedSearch=undefined;},
  nextCachedOpen(mode:typeof nextCachedOpen){nextCachedOpen=mode;},releaseCachedOpen(){releaseCachedOpen?.();releaseCachedOpen=undefined;},
  revokeSearch(accountId:string){searchGenerations.set(accountId,(searchGenerations.get(accountId)??0)+1);publish(accountId);},
  enableCachedSearch(){
    if(cachedSearchEnabled)return;cachedSearchEnabled=true;
    for(const accountId of ["Alpha","Beta"]){
      for(let index=0;index<400;++index)records.get(accountId)!.push({rowKey:String(10000+index),messageId:"cached-"+index,
        topicId:index%2===0?"forum-remote":null,direction:index%4===0?"in":"out",sentAt:String(100+Math.floor(index/2)),senderName:"Cache sender",
        text:accountId+" real cached body "+index+" 😀 <literal>",entities:[],mediaKind:null,attachment:null,edited:false,deleted:false,delivery:null,replyTo:null});
      publish(accountId);
    }
  },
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
  notificationExceptions() { notificationExceptions.enable(client); },
  wallpaperWrites: notificationExceptions.wallpaperWrites, replaceWallpaperImage: notificationExceptions.replaceWallpaperImage,
  notificationModeWrites: notificationExceptions.writes, notificationExceptionLists: notificationExceptions.lists,
  notificationSoundWrites: notificationExceptions.soundWrites, cancelNotificationSound: notificationExceptions.cancelSound,
  holdNotificationMode: notificationExceptions.holdNext, releaseNotificationMode: notificationExceptions.release,
  notificationModeHeld: notificationExceptions.held, replaceNotificationScope: notificationExceptions.replace,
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
  removeTopic(accountId: string, id: string) {
    const topics = topicCache.get(accountId)!;
    const index = topics.findIndex(row => row.thread.topicId === id);
    if (index < 0) return null;
    const [row] = topics.splice(index, 1);
    publishTopics(accountId);
    return { row, index };
  },
  restoreTopic({ row, index }: { row: TopicSummary; index: number }) {
    const { accountId, topicId } = row.thread;
    const topics = topicCache.get(accountId)!;
    if (topics.some(item => item.thread.topicId === topicId)) throw Error("Synthetic topic already exists");
    topics.splice(index, 0, row);
    publishTopics(accountId);
  },
  refreshParent(accountId:string){publish(accountId);},
  parentPosting(accountId:string,value:boolean|null){forumPosting.set(accountId,value);publish(accountId);},
  memberCalls:()=>memberCalls,nextMembers(mode:typeof nextMembers){nextMembers=mode;},
  releaseMembers(){releaseMembers?.();releaseMembers=undefined;},
  chatScope(accountId:string,kind:string,topicId:string|null){chatScopes.set(accountId,{kind,topicId});publish(accountId);},
  mediaCalls:()=>mediaCalls,nextMedia(mode:typeof nextMedia){nextMedia=mode;},
  releaseMedia(){releaseMedia?.();releaseMedia=undefined;},
  mediaCaption(variant:typeof mediaTextVariant){mediaTextVariant=variant;},
  mediaCapability(value:boolean|{kinds?:(string|number|null)[]|null}){plugin.capabilities!["media.search"]=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
  ...leaving.controls,
  chatLeaveTarget(enabled:boolean){if(enabled&&!leaveTargetEnabled){leaveOriginalScope=chatScopes.get("Alpha");leaveOriginalForum=forums.has("Alpha");chatScopes.set("Alpha",{kind:"group",topicId:null});forums.delete("Alpha");}else if(!enabled&&leaveTargetEnabled){if(leaveOriginalScope)chatScopes.set("Alpha",leaveOriginalScope);else chatScopes.delete("Alpha");if(leaveOriginalForum)forums.add("Alpha");}leaveTargetEnabled=enabled;publish("Alpha");},
  pinnedOrderIsolationReads:()=>({inventory:pinnedIsolationInventoryReads,chats:pinnedIsolationChatReads}),
  folderRulesEnabled(value:boolean){manualCachedTitle=null;foldersEnabled=value;folderDefault=true;folderExplicit=true;++folderRevision;folderContexts.clear();folderRules.enable(value);publishFolders("Alpha");publishFolders("Beta");},
  folderRulesCalls:folderRules.calls,nextFolderRules:folderRules.next,releaseFolderRules:folderRules.release,folderRulesLateNotice:folderRules.late,invalidateFolderRules:folderRules.invalidate,
  accountSignOutEnabled:accountSignOut.enable,accountSignOutCalls:accountSignOut.calls,nextAccountSignOut:accountSignOut.next,releaseAccountSignOut:accountSignOut.release,accountSignOutLateNotice:accountSignOut.late,invalidateAccountSignOut:accountSignOut.invalidate,resetAccountSignOut:accountSignOut.reset,
  pinnedOrderEnabled:pinnedOrder.enable,pinnedOrderCalls:pinnedOrder.calls,nextPinnedOrder:pinnedOrder.next,releasePinnedOrder:pinnedOrder.release,pinnedOrderLateNotice:pinnedOrder.late,invalidatePinnedOrder:pinnedOrder.invalidate,
  ownProfileEnabled(enabled:boolean){ownProfileEnabled=enabled;ownProfile.enable(enabled);},
  ownProfileCalls:ownProfile.calls,ownProfileDiscarded:ownProfile.discarded,ownProfileHeld:ownProfile.held,nextOwnProfile:ownProfile.next,releaseOwnProfile:ownProfile.release,invalidateOwnProfile:ownProfile.invalidate,
  profilePhotos(enabled:boolean){if(enabled&&!profilePhotosEnabled)originalProfilePhotoCapability=plugin.capabilities!["profile.photos"];profilePhotosEnabled=enabled;profilePhotoProofs.clear();
    if(enabled)plugin.capabilities!["profile.photos"]=true;else if(originalProfilePhotoCapability===undefined)delete plugin.capabilities!["profile.photos"];else plugin.capabilities!["profile.photos"]=originalProfilePhotoCapability;
    listeners.forEach(listener=>listener({kind:"inventory"}));},
  profilePhotoLongLabel(value:boolean){profilePhotoLongLabel=value;},
  profilePhotoHeld:()=>releaseProfilePhoto!==undefined,
  profilePhotoCalls:()=>profilePhotoCalls,nextProfilePhoto(mode:typeof nextProfilePhoto){nextProfilePhoto=mode;},releaseProfilePhoto(){releaseProfilePhoto?.();releaseProfilePhoto=undefined;},
  expireProfilePhotoProofs(){profilePhotoProofs.clear();},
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
