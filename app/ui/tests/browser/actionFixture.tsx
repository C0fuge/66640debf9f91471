import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import type { AccountSummary, Attachment, ChatSummary, CoreChange, CoreClient, CoreRequest, Message, PinnedPage, PinnedPreview, PluginSummary, ThreadKey } from "../../src/core";
import "../../src/styles.css";

const plugin: PluginSummary = { pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running", authMethods: [], settingsSchema: null,
  capabilities: { edit: true, "send.entities": true, delete: true, "delete.for_me": false, pin: true, unpin: true } };
const accounts: AccountSummary[] = ["Alpha", "Beta"].map(accountId => ({ accountId, label: accountId, pluginId: "fixture", enabled: true, phase: "running" as const, state: "connected", reconnecting: false }));
const listeners = new Set<(event: CoreChange) => void>();
const calls: CoreRequest[] = [];
const sends: CoreRequest[] = [];
const pinnedCalls: CoreRequest[] = [];
const pinnedAttachments = new Map<string, Attachment>();
let nextPinned: "normal" | "hold" | "error" | "foreign" | "empty" = "normal";
let releasePinned: (() => void) | undefined;
let next: "normal" | "unknown" | "hold" = "normal";
let release: (() => void) | undefined;
let historyAvailable = true;
const records = new Map<string, Message[]>();
for (const account of accounts) {
  records.set(account.accountId, [
    { rowKey: "1", messageId: "outgoing", topicId: null, direction: "out", senderName: null, sentAt: "0", text: account.accountId + " original 😀", entities: [{ type: "bold", offset: 0, length: 5 }], mediaKind: null, edited: false, deleted: false, delivery: "sent", replyTo: null },
    { rowKey: "2", messageId: "incoming", topicId: "topic-1", direction: "in", senderName: "Fixture sender", sentAt: "1", text: account.accountId + " incoming", entities: [], mediaKind: null, edited: false, deleted: false, delivery: null, replyTo: null },
    { rowKey: "3", messageId: "local:fixture", topicId: null, direction: "out", senderName: null, sentAt: "2", text: "Provisional", entities: [], mediaKind: null, edited: false, deleted: false, delivery: "sending", replyTo: null },
  ]);
}
function publish(accountId: string) { listeners.forEach(listener => listener({ kind: "account", accountId })); }
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "chat", topicId: null }, title: accountId + " chat", kind: "group", archived: false, pinned: false, muted: false,
    canPost: true, unreadCount: 0, markedUnread: false, lastMessageAt: "0", lastMessagePreview: "Synthetic conversation", lastMessageKind: null };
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
  listFileStages: async () => ({ sessionId: "0".repeat(32), items: [], nextCursor: null, remainingRequestKeys: 4096 }),
  cancelFileSelection: async () => { throw { code: "unsupported" }; },
  enqueueFile: async () => { throw { code: "unsupported" }; },
  refreshChatFlags: unused, setChatFlag: unused,
  refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  startMediaDownload: unused, startMediaSave: unused, cancelMediaJob: unused,
  listMediaJobs: async () => ({ sessionId: "fixture-session", jobs: [], nextCursor: null, remainingRequestKeys: 4096 }),
  votePoll: unused, closePoll: unused, refreshPoll: unused,
  subscribe: async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; },
  inventory: async () => structuredClone({ composerAccess: { chooseFile: false }, mediaAccess: { saveCopy: false }, plugins: [plugin], accounts }),
  listChats: async ({ accountId }) => [chat(accountId)],
  history: async ({ thread }) => {
    if (!historyAvailable) throw { code: "unavailable" };
    return { items: structuredClone(records.get(thread.accountId)!).map(message => ({ kind: "message" as const, message })), moreOlder: false, moreNewer: false,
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
