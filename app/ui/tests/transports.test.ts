import assert from "node:assert/strict";
import test from "node:test";
import { createBrowserClient, takeToken } from "../src/core/adapters/browser";
import { createClient, isChange } from "../src/core/adapters/client";
import type { CoreClient,GroupPermissions,GroupPermissionsView } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";

class FakeSocket {
  protocol = "ch-core-v1";
  sent: Record<string, unknown>[] = [];
  onopen?: () => void;
  onmessage?: (event: { data: string }) => void;
  onclose?: () => void;
  send(frame: string) { this.sent.push(JSON.parse(frame)); }
  close() { this.onclose?.(); }
  receive(value: unknown) { this.onmessage?.({ data: JSON.stringify(value) }); }
  authenticate() {
    this.onopen?.();
    this.receive({ ready: true });
  }
}

test("storage failure control is decoded without replaying any action", async () => {
  assert.equal(isChange({ kind: "storageUnavailable" }), true);
  assert.equal(isChange({ kind: "storage_unavailable" }), false);
  assert.equal(isChange({ kind: 42 }), false);
  const socket = new FakeSocket();
  const client = createBrowserClient("ephemeral", () => socket as unknown as WebSocket);
  const seen: string[] = [];
  const subscription = client.subscribe(change => seen.push(change.kind));
  socket.authenticate();
  const stop = await subscription;
  socket.receive({ change: { kind: "storageUnavailable" } });
  socket.receive({ change: { kind: "reset" } });
  assert.deepEqual(seen, ["reset", "storageUnavailable", "reset"]);
  assert.deepEqual(socket.sent, [{ token: "ephemeral" }]);
  stop(); socket.close();
});

test("only a loopback fragment supplies the token and it is removed from browser history", () => {
  function read(url: string) {
    let replaced: string | undefined;
    const history = { replaceState: (_state: unknown, _unused: string, path: string) => { replaced = path; } };
    const token = takeToken(new URL(url) as unknown as Location, history as unknown as History);
    return { token, replaced };
  }
  assert.deepEqual(read("http://127.0.0.1:5173/?tab=a#token=temporary&tab=b"),
    { token: "temporary", replaced: "/?tab=a#tab=b" });
  assert.equal(read("http://127.0.0.1:5173/?token=query").token, null);
  assert.equal(read("http://localhost:5173/#token=temporary").token, null);
});

test("core failures use safe messages, unexpected replies and transport errors reject generically", async () => {
  for (const [send, code] of [
    [async () => ({ ok: false, error: { code: "conflict", message: "<private>" } }), "conflict"],
    [async () => ({ ok: true }), "unavailable"],
    [async () => { throw new Error("<private>"); }, "unavailable"],
  ] as const) {
    const client = createClient(send, async () => () => {});
    await assert.rejects(client.inventory({}), error => {
      const failure = error as { code: string; message: string };
      return failure.code === code && !failure.message.includes("<private>");
    });
  }
});

test("browser correlates out-of-order replies, rejects pending sends and never replays them after reconnect", async () => {
  const sockets: FakeSocket[] = [];
  let reconnectStarted!: () => void;
  const reconnected = new Promise<void>(resolve => { reconnectStarted = resolve; });
  const client = createBrowserClient("ephemeral", () => {
    const socket = new FakeSocket();
    sockets.push(socket);
    if (sockets.length === 2) reconnectStarted();
    return socket as unknown as WebSocket;
  });
  const events: string[] = [];
  const subscribed = client.subscribe(change => events.push(change.kind));
  const first = sockets[0];
  first.authenticate();
  const stop = await subscribed;
  assert.deepEqual([...first.sent], [{ token: "ephemeral" }]);
  const inventory = client.inventory({});
  const chats = client.listChats({ accountId: "account", archived: false });
  first.receive({ id: first.sent[2].id, reply: { ok: true, value: [] } });
  first.receive({ id: first.sent[1].id, reply: { ok: true, value: { plugins: [], accounts: [], mediaAccess: { saveCopy: false } } } });
  assert.deepEqual(await inventory, { plugins: [], accounts: [], mediaAccess: { saveCopy: false } });
  assert.deepEqual(await chats, []);
  first.receive({ change: { kind: "inventory" } });
  const send = client.enqueueText({ thread: { accountId: "account", chatId: "chat", topicId: null }, text: "draft" });
  const rejected = assert.rejects(send, { code: "unavailable", outcomeUnknown: true });
  first.close();
  await rejected;
  await reconnected;
  const second = sockets[1];
  second.authenticate();
  assert.deepEqual(second.sent, [{ token: "ephemeral" }]);
  assert.deepEqual(events, ["reset", "inventory", "reset", "reset"]);
  stop();
  stop();
  second.receive({ change: { kind: "inventory" } });
  assert.equal(events.length, 4);
  second.close();
});

test("browser retains all 16 server slots through local timeouts until a reply arrives", async context => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const socket = new FakeSocket();
  const client = createBrowserClient("ephemeral", () => socket as unknown as WebSocket);
  const subscribed = client.subscribe(() => {});
  socket.authenticate();
  const stop = await subscribed;
  const thread = { accountId: "account", chatId: "chat", topicId: null };
  const timedOut = assert.rejects(client.enqueueText({ thread, text: "first" }), { code: "unavailable", outcomeUnknown: true });
  context.mock.timers.tick(1);
  const accepted = client.enqueueText({ thread, text: "second" });
  const reads = Array.from({ length: 14 }, () => client.inventory({}));
  await assert.rejects(client.inventory({}), { code: "unavailable" });
  assert.equal(socket.sent.length, 17); // Handshake plus 16 requests.

  context.mock.timers.tick(29_999);
  await timedOut;
  await assert.rejects(client.inventory({}), { code: "unavailable" });
  assert.equal(socket.sent.length, 17);

  // The late reply frees one slot. The next request cannot consume a second slot.
  socket.receive({ id: socket.sent[1].id, reply: { ok: true, value: { id: "first" } } });
  const replacement = client.inventory({});
  await assert.rejects(client.inventory({}), { code: "unavailable" });
  assert.equal(socket.sent.length, 18);
  socket.receive({ id: socket.sent[2].id, reply: { ok: true, value: { id: "second" } } });
  assert.equal((await accepted).id, "second");
  const inventory = { accounts: [], plugins: [], mediaAccess: { saveCopy: false } };
  for (const frame of socket.sent.slice(3)) {
    socket.receive({ id: frame.id, reply: { ok: true, value: inventory } });
  }
  assert.deepEqual(await replacement, inventory);
  await Promise.all(reads);
  stop();
  socket.close();
});

test("a forward batch deadline closes its original socket before settling and never replays to a replacement", async context => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  class DelayedCloseSocket extends FakeSocket {
    closeRequests = 0;
    override close() { ++this.closeRequests; }
    completeClose() { this.onclose?.(); }
  }
  const sockets: DelayedCloseSocket[] = [];
  const client = createBrowserClient("ephemeral", () => {
    const socket = new DelayedCloseSocket();
    sockets.push(socket);
    return socket as unknown as WebSocket;
  });
  const resets: string[] = [];
  const subscription = client.subscribe(change => resets.push(change.kind));
  const original = sockets[0];
  original.authenticate();
  const stop = await subscription;
  assert.ok(client.forwardMessageToChats);
  const input = {
    thread: { accountId: "owner", chatId: "source", topicId: null },
    context: "a".repeat(32),
    targetChatIds: ["one", "two"],
  };
  let settled = false;
  const batch = client.forwardMessageToChats(input).finally(() => { settled = true; });
  const rejected = assert.rejects(batch, { code: "unavailable", outcomeUnknown: true, retrySafe: false });
  const ordinary = assert.rejects(client.inventory({}), { code: "unavailable" });
  context.mock.timers.tick(30_000);
  await ordinary;
  assert.equal(original.closeRequests, 0, "ordinary timeout must not close an active batch's socket");
  context.mock.timers.tick(219_999);
  assert.equal(settled, false);
  assert.equal(original.closeRequests, 0, "an original batch may outlive the 65s single-send timeout");
  context.mock.timers.tick(1);
  assert.equal(original.closeRequests, 1);
  assert.deepEqual(resets, ["reset"]);

  const value = { items: input.targetChatIds.map(chatId => ({ chatId, status: "sent" })) };
  original.receive({ id: original.sent[1].id, reply: { ok: true, value } });
  await assert.rejects(client.inventory({}), { code: "unavailable" });
  assert.equal(settled, false, "session close, not a late receipt or the timeout alone, settles the batch");
  assert.equal(original.sent.length, 3);

  original.completeClose();
  await rejected;
  assert.equal(original.closeRequests, 1);
  assert.deepEqual(resets, ["reset", "reset"]);
  context.mock.timers.tick(350);
  const replacement = sockets[1];
  replacement.authenticate();
  assert.deepEqual([...replacement.sent], [{ token: "ephemeral" }], "reconnect must not replay the lost batch");
  const next = client.forwardMessageToChats({ ...input, context: "b".repeat(32) });
  replacement.receive({ id: replacement.sent[1].id, reply: { ok: true, value } });
  assert.deepEqual(await next, value);
  context.mock.timers.tick(250_000);
  assert.equal(replacement.closeRequests, 0, "a completed batch must leave no socket-close deadline");
  stop();
  replacement.completeClose();
});

test("native media starts and cancellation classify lost replies as unknown while listing stays a read", async () => {
  const client = createNativeClient(async () => { throw new Error("private local path"); });
  const thread = { accountId: "a", chatId: "c", topicId: "topic" };
  const start = { thread, messageId: "m", sessionId: "session", requestKey: "intent" };
  for (const request of [() => client.startMediaDownload(start), () => client.startMediaSave(start),
    () => client.cancelMediaJob({ thread, sessionId: "session", jobId: "job" })]) {
    await assert.rejects(request(), { code: "unavailable", outcomeUnknown: true });
  }
  await assert.rejects(client.listMediaJobs({ thread, cursor: null, requestKey: "intent" }), cause => {
    const error = cause as { outcomeUnknown?: boolean; message: string };
    return error.outcomeUnknown !== true && !error.message.includes("private");
  });
});

test("browser disconnect never replays media side effects and keeps keys and thread on the wire", async () => {
  const socket = new FakeSocket();
  const client = createBrowserClient("ephemeral", () => socket as unknown as WebSocket);
  const subscribed = client.subscribe(() => {});
  socket.authenticate();
  const stop = await subscribed;
  const thread = { accountId: "a", chatId: "c", topicId: "topic" };
  const start = { thread, messageId: "m", sessionId: "session", requestKey: "intent" };
  const pending = [client.startMediaDownload(start), client.startMediaSave(start),
    client.cancelMediaJob({ thread, sessionId: "session", jobId: "job" })]
    .map(reply => assert.rejects(reply, { code: "unavailable", outcomeUnknown: true }));
  assert.deepEqual((socket.sent[1].request as { params: unknown }).params, start);
  const read = assert.rejects(client.listMediaJobs({ thread, cursor: null, requestKey: null }), cause =>
    (cause as { outcomeUnknown?: boolean }).outcomeUnknown !== true);
  socket.close();
  await Promise.all([...pending, read]);
  stop();
  assert.equal(socket.sent.length, 5, "only explicit requests were sent");
});

test("reaction replacement alone is a write; refresh and reactor-page transport failures stay ordinary reads", async () => {
  const client = createNativeClient(async () => { throw new Error("private reaction details"); });
  const target = { thread: { accountId: "a", chatId: "c", topicId: "42" }, messageId: "m" };
  const proof = { ...target, sessionId: "reaction-session", contextToken: "proof" };
  await assert.rejects(client.setMessageReactions({ ...proof, keys: [{ kind: "emoji", emoji: "❤️" }] }), { code: "unavailable", outcomeUnknown: true });
  for (const read of [() => client.refreshMessageReactions(target), () => client.listMessageReactors({ ...proof, key: null, cursor: null })]) {
    await assert.rejects(read(), cause => {
      const error = cause as { outcomeUnknown?: boolean; message: string };
      return error.outcomeUnknown !== true && !error.message.includes("private");
    });
  }
});

test("file mutations classify lost native replies while stage listing remains a read", async () => {
  const client = createNativeClient(async () => { throw new Error("private file chooser details"); });
  const thread = { accountId: "a", chatId: "c", topicId: "topic" };
  const target = { thread, sessionId: "1".repeat(32), stageId: "2".repeat(32) };
  for (const request of [() => client.startFileSelection({ thread, sessionId: target.sessionId, requestKey: "selection" }),
    () => client.cancelFileSelection(target), () => client.enqueueFile({ ...target, caption: "", asFile: false, spoiler: false })]) {
    await assert.rejects(request(), { code: "unavailable", outcomeUnknown: true });
  }
  await assert.rejects(client.listFileStages({ thread, cursor: null, requestKey: null }), cause =>
    (cause as { outcomeUnknown?: boolean }).outcomeUnknown !== true);
});

test("browser disconnect never replays file side effects", async () => {
  const socket = new FakeSocket();
  const client = createBrowserClient("ephemeral", () => socket as unknown as WebSocket);
  const subscribed = client.subscribe(() => {}); socket.authenticate(); const stop = await subscribed;
  const thread = { accountId: "a", chatId: "c", topicId: "topic" };
  const target = { thread, sessionId: "1".repeat(32), stageId: "2".repeat(32) };
  const pending = [client.startFileSelection({ thread, sessionId: target.sessionId, requestKey: "selection" }),
    client.cancelFileSelection(target), client.enqueueFile({ ...target, caption: "", asFile: false, spoiler: false })]
    .map(reply => assert.rejects(reply, { code: "unavailable", outcomeUnknown: true }));
  const read = assert.rejects(client.listFileStages({ thread, cursor: null, requestKey: "selection" }), cause =>
    (cause as { outcomeUnknown?: boolean }).outcomeUnknown !== true);
  assert.equal(socket.sent.length, 5); socket.close(); await Promise.all([...pending, read]); assert.equal(socket.sent.length, 5); stop();
});


test("a malformed uncertainty marker cannot turn a lost file mutation into a settled refusal", async () => {
  const client = createNativeClient(async () => ({ ok: false, error: { code: "unavailable", outcomeUnknown: "true" } }));
  await assert.rejects(client.startFileSelection({ thread: { accountId: "a", chatId: "c", topicId: null }, sessionId: "1".repeat(32), requestKey: "selection" }),
    { code: "unavailable", outcomeUnknown: true });
});

test("chat flag transport loss classifies the setter as uncertain and refresh as an ordinary read", async () => {
  const client = createNativeClient(async () => { throw new Error("fixture transport closed"); });
  const thread = { accountId: "Alpha", chatId: "same", topicId: null };
  await assert.rejects(client.setChatFlag({ thread, sessionId: "run", contextToken: "proof", flag: "markedUnread", value: false }),
    { code: "unavailable", outcomeUnknown: true });
  await assert.rejects(client.refreshChatFlags({ thread }), error => (error as { outcomeUnknown?: boolean }).outcomeUnknown === undefined);
});

test("text admission is a native mutation for lost, malformed and explicit unknown replies", async () => {
  const thread = { accountId: "a", chatId: "c", topicId: null };
  for (const invoke of [
    async () => { throw Error("private transport failure"); },
    async () => ({ ok: true }),
    async () => ({ ok: false, error: { code: "internal", outcomeUnknown: true, message: "private worker failure" } }),
    async () => ({ ok: false, error: { code: "internal", outcomeUnknown: "true" } }),
  ]) {
    const core = createNativeClient(invoke);
    await assert.rejects(core.enqueueText({ thread, text: "draft" }), cause => {
      const error = cause as { outcomeUnknown?: boolean; message: string };
      return error.outcomeUnknown === true && !error.message.includes("private");
    });
  }
  const refused = createNativeClient(async () => ({ ok: false, error: { code: "conflict" } }));
  await assert.rejects(refused.enqueueText({ thread, text: "draft" }), cause =>
    (cause as { code: string; outcomeUnknown?: boolean }).code === "conflict" &&
    (cause as { outcomeUnknown?: boolean }).outcomeUnknown !== true);
});

test("only the fixed unavailable storage reason survives sanitized replies", async () => {
  for (const [code, reason, expected] of [
    ["unavailable", "storageUnavailable", "storageUnavailable"],
    ["unavailable", "/private/data", undefined],
    ["conflict", "storageUnavailable", undefined],
  ] as const) {
    const client = createClient(async () => ({ ok: false, error: { code, reason, message: "/private/data" } }), async () => () => {});
    await assert.rejects(client.inventory({}), cause => {
      const failure = cause as { reason?: string; message: string };
      return failure.reason === expected && !failure.message.includes("/private/data");
    });
  }
});

test("whole-chat settings are native non-replayable writes with unchanged tagged requests", async () => {
  const thread = { accountId: "Alpha", chatId: "same", topicId: null };
  const proof = { thread, sessionId: "run", contextToken: "proof" };
  const client = createNativeClient(async () => { throw Error("fixture transport loss"); });
  await assert.rejects(client.setChatFlag({ ...proof, flag: "muted", value: true, muteUntil: "2000000000000" }), { code: "unavailable", outcomeUnknown: true });
  await assert.rejects(client.setChatAutoDelete({ ...proof, seconds: 0 }), { code: "unavailable", outcomeUnknown: true });
  const socket = new FakeSocket();
  const browser = createBrowserClient("ephemeral", () => socket as unknown as WebSocket);
  const subscribed = browser.subscribe(() => {}); socket.authenticate(); const stop = await subscribed;
  const pending = [browser.setChatFlag({ ...proof, flag: "muted", value: false }), browser.setChatAutoDelete({ ...proof, seconds: 3600 })]
    .map(p => assert.rejects(p, { code: "unavailable", outcomeUnknown: true }));
  assert.deepEqual(socket.sent.slice(1).map(frame => frame.request), [
    { method: "setChatFlag", params: { ...proof, flag: "muted", value: false } },
    { method: "setChatAutoDelete", params: { ...proof, seconds: 3600 } },
  ]);
  socket.close(); await Promise.all(pending); stop(); assert.equal(socket.sent.length, 3);
});

test("all four manual folder setters classify malformed/lost replies as nonreplayable on both transports",async()=>{
  const setters=(client:CoreClient)=>[
    ()=>client.createChatFolder({accountId:"a",context:"proof",title:"New",chatChoiceIds:["issued-choice"]}),
    ()=>client.renameChatFolder({accountId:"a",context:"proof",folderId:"2",title:"New"}),
    ()=>client.deleteChatFolder({accountId:"a",context:"proof",folderId:"2"}),
    ()=>client.setChatFolderChats({accountId:"a",context:"proof",folderId:"2",addChoiceIds:["issued-choice"],removeMemberIds:["issued-member"]})];
  for(const transport of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:false,error:{code:"unavailable",outcomeUnknown:true,retrySafe:false}})]){
    const client=createNativeClient(transport);for(const write of setters(client))await assert.rejects(write(),{code:"unavailable",outcomeUnknown:true,retrySafe:false});

  }
  await assert.rejects(createNativeClient(async()=>{throw Error("private");}).readFolderManagement({accountId:"a",query:""}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown!==true);
  const socket=new FakeSocket(),client=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=client.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const pending=setters(client).map(write=>assert.rejects(write(),{code:"unavailable",outcomeUnknown:true,retrySafe:false}));
  assert.equal(socket.sent.length,5);socket.close();await Promise.all(pending);assert.equal(socket.sent.length,5);stop();
});

test("group title/about are nonreplayable on both transports; fresh metadata remains an ordinary read",async()=>{
  const writes=(client:CoreClient)=>[
    ()=>client.setGroupTitle({thread:{accountId:"a",chatId:"group",topicId:null},context:"proof",title:"Exact title"}),
    ()=>client.setGroupAbout({thread:{accountId:"a",chatId:"group",topicId:null},context:"proof",about:""})];
  for(const invoke of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:false,error:{code:"unavailable",outcomeUnknown:true,retrySafe:false}})]){
    const client=createNativeClient(invoke);for(const write of writes(client))await assert.rejects(write(),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
  }
  await assert.rejects(createNativeClient(async()=>{throw Error("private");}).readGroupMetadata({thread:{accountId:"a",chatId:"group",topicId:null}}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown!==true);
  const socket=new FakeSocket(),client=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=client.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const pending=writes(client).map(write=>assert.rejects(write(),{code:"unavailable",outcomeUnknown:true,retrySafe:false}));assert.equal(socket.sent.length,3);socket.close();await Promise.all(pending);assert.equal(socket.sent.length,3);stop();
});

test("metadata setter success requires literal null on native and browser transports",async()=>{
  const writes=(client:CoreClient)=>[
    ()=>client.setGroupTitle({thread:{accountId:"a",chatId:"group",topicId:null},context:"proof",title:"Exact"}),
    ()=>client.setGroupAbout({thread:{accountId:"a",chatId:"group",topicId:null},context:"proof",about:""})];
  for(const value of [{},true,[]]){
    const native=createNativeClient(async()=>({ok:true,value}));
    for(const write of writes(native))await assert.rejects(write(),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
    const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    const pending=writes(browser).map(write=>assert.rejects(write(),{code:"unavailable",outcomeUnknown:true,retrySafe:false}));
    for(const frame of socket.sent.slice(1))socket.receive({id:frame.id,reply:{ok:true,value}});
    await Promise.all(pending);assert.equal(socket.sent.length,3,"malformed success is never replayed");stop();
  }
  for(const write of writes(createNativeClient(async()=>({ok:true,value:null}))))assert.equal(await write(),null);
});

test("slow mode is nonreplayable on both transports, accepts only literal null, and read failures remain reads",async()=>{
  const thread={accountId:"a",chatId:"group",topicId:null},params={thread,context:"proof",seconds:5};
  for(const invoke of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:true,value:{}}),async()=>({ok:true,value:true}),async()=>({ok:false,error:{code:"unavailable",outcomeUnknown:true,retrySafe:false}})]){
    await assert.rejects(createNativeClient(invoke).setGroupSlowMode(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
  }
  assert.equal(await createNativeClient(async()=>({ok:true,value:null})).setGroupSlowMode(params),null);
  await assert.rejects(createNativeClient(async()=>{throw Error("private");}).readGroupSlowMode({thread}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown!==true);
  for(const value of [{},true,[],null]){
    const socket=new FakeSocket(),client=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=client.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    const pending=value===null?client.setGroupSlowMode(params):assert.rejects(client.setGroupSlowMode(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
    socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});await pending;assert.equal(socket.sent.length,2);stop();
  }
  const socket=new FakeSocket(),client=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=client.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const pending=assert.rejects(client.setGroupSlowMode(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});assert.equal(socket.sent.length,2);socket.close();await pending;assert.equal(socket.sent.length,2);stop();
});

test("invite has its own strict object success decoder on both transports, leaving all seven null setters strict",async()=>{
  const link="https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_"+"x".repeat(128),params={thread:{accountId:"account",chatId:"group",topicId:null},context:"proof",revoke:false};
  const malformed=[null,{},true,{link:""},{link:link+"\n"},{link,extra:"private"},{link:"https://t.me/username"}];
  for(const value of [{link},...malformed]){
    const native=createNativeClient(async()=>({ok:true,value}));
    const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    const pending=browser.useGroupInviteLink(params);const checked=value!==null&&typeof value==="object"&&Object.keys(value).length===1&&"link" in value&&value.link===link;
    const browserCheck=checked?pending:assert.rejects(pending,{code:"unavailable",outcomeUnknown:true,retrySafe:false});
    socket.receive({id:"1",reply:{ok:true,value}});
    if(checked){assert.deepEqual(await native.useGroupInviteLink(params),{link});assert.deepEqual(await browserCheck,{link});}
    else{await assert.rejects(native.useGroupInviteLink(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});await browserCheck;}
    assert.deepEqual(socket.sent[1].request,{method:"useGroupInviteLink",params});assert.equal(socket.sent.length,2);stop();socket.close();
  }
  const client=createNativeClient(async()=>({ok:true,value:{link}}));
  const setters=[()=>client.setGroupTitle({...params,title:"Exact"}),()=>client.setGroupAbout({...params,about:"Exact"}),()=>client.setGroupSlowMode({...params,seconds:5}),
    ()=>client.createChatFolder({accountId:"account",context:"proof",title:"New",chatChoiceIds:[]}),()=>client.renameChatFolder({accountId:"account",context:"proof",folderId:"2",title:"New"}),
    ()=>client.deleteChatFolder({accountId:"account",context:"proof",folderId:"2"}),()=>client.setChatFolderChats({accountId:"account",context:"proof",folderId:"2",addChoiceIds:[],removeMemberIds:[]})];
  for(const setter of setters)await assert.rejects(setter(),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
});
test("invite transport loss/invalid error is nonreplayable with sanitized errors; read is ordinary",async()=>{
  const link="https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_"+"x".repeat(128),params={thread:{accountId:"account",chatId:"group",topicId:null},context:"proof",revoke:true};
  for(const invoke of [async()=>{throw Error(link);},async()=>({ok:true}),async()=>({ok:false,error:{code:"internal",outcomeUnknown:"true",message:link}}),async()=>({ok:false,error:{code:"internal",outcomeUnknown:true,message:link}})]){
    await assert.rejects(createNativeClient(invoke).useGroupInviteLink(params),cause=>{const error=cause as {outcomeUnknown:boolean;retrySafe:boolean};return error.outcomeUnknown===true&&error.retrySafe===false&&!JSON.stringify(error).includes(link);});
  }
  await assert.rejects(createNativeClient(async()=>{throw Error(link);}).readGroupInviteLink({thread:params.thread}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
  await assert.rejects(createNativeClient(async()=>({ok:false,error:{code:"conflict",message:link}})).useGroupInviteLink(params),{code:"conflict"});
  const socket=new FakeSocket(),client=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=client.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const reading=assert.rejects(client.readGroupInviteLink({thread:params.thread}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined),pending=assert.rejects(client.useGroupInviteLink(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.close();await Promise.all([reading,pending]);assert.equal(socket.sent.length,3);stop();
});

test("permissions transports accept literal null only, never replay a lost setter, and preserve ordinary read failures",async()=>{
  const params={thread:{accountId:"account",chatId:"group",topicId:null},context:"original-proof",permissions:{invite_users:false,pin_messages:true,send_plain:false,embed_links:false,send_photos:true,send_videos:false,send_roundvideos:true,send_audios:false,send_voices:true,send_docs:false,send_sticker_group:true,send_polls:false,send_reactions:true}};
  for(const value of [undefined,{},[],true,false,1,null]){
    const native=createNativeClient(async()=>({ok:true,value}));
    const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    const pending=value===null?browser.setGroupPermissions(params):assert.rejects(browser.setGroupPermissions(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
    socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
    if(value===null){assert.equal(await native.setGroupPermissions(params),null);assert.equal(await pending,null);}
    else{await assert.rejects(native.setGroupPermissions(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});await pending;}
    assert.deepEqual(socket.sent[1].request,{method:"setGroupPermissions",params});assert.equal(socket.sent.length,2);stop();socket.close();
  }
  for(const invoke of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:false,error:{code:"internal",outcomeUnknown:"true"}}),async()=>({ok:false,error:{code:"unavailable",outcomeUnknown:true}})])await assert.rejects(createNativeClient(invoke).setGroupPermissions(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
  await assert.rejects(createNativeClient(async()=>{throw Error("private");}).readGroupPermissions({thread:params.thread}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
  const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const read=assert.rejects(browser.readGroupPermissions({thread:params.thread}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
  const write=assert.rejects(browser.setGroupPermissions(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.close();await Promise.all([read,write]);assert.equal(socket.sent.length,3);stop();
});
test("both permissions transports retain required writableKeys, actual profile order and read-only or unsupported sending observations",async()=>{
  const thread={accountId:"account",chatId:"group",topicId:null},base={invite_users:true,pin_messages:false,change_info:true},keys=Object.keys(base),sending:GroupPermissions={...base,
    send_plain:true,send_photos:false,send_videos:true,send_roundvideos:false,send_audios:true,send_voices:false,send_docs:true,send_sticker_group:false,embed_links:true,send_polls:false,send_reactions:true},expanded=Object.keys(sending).reverse();
  for(const [profile,permissions,writableKeys] of [[keys,base,keys],[expanded,sending,expanded],[expanded,base,expanded.filter(key=>keys.includes(key))],[expanded,sending,[]]] as const){
    const observation:GroupPermissionsView={thread,context:writableKeys.length?"original-proof":null,title:"Fresh group",kind:"supergroup",permissions,keys:[...profile],writableKeys:[...writableKeys],canSet:writableKeys.length>0};
    const native=createNativeClient(async()=>({ok:true,value:observation}));assert.deepEqual(await native.readGroupPermissions({thread}),observation);
    const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    const pending=browser.readGroupPermissions({thread});socket.receive({id:socket.sent[1].id,reply:{ok:true,value:observation}});assert.deepEqual(await pending,observation);assert.deepEqual(socket.sent[1].request,{method:"readGroupPermissions",params:{thread}});stop();socket.close();
  }
});
test("adding permissions leaves every older null setter and invite's distinct object success strict on both transports",async()=>{
  const link="https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_abc",params={thread:{accountId:"account",chatId:"group",topicId:null},context:"original-proof"};
  const writes=(client:CoreClient)=>[
    ()=>client.setGroupTitle({...params,title:"Exact"}),()=>client.setGroupAbout({...params,about:"Exact"}),()=>client.setGroupSlowMode({...params,seconds:5}),()=>client.setGroupPermissions({...params,permissions:{change_info:false}}),
    ()=>client.createChatFolder({accountId:"account",context:"proof",title:"New",chatChoiceIds:[]}),()=>client.renameChatFolder({accountId:"account",context:"proof",folderId:"2",title:"New"}),
    ()=>client.deleteChatFolder({accountId:"account",context:"proof",folderId:"2"}),()=>client.setChatFolderChats({accountId:"account",context:"proof",folderId:"2",addChoiceIds:[],removeMemberIds:[]})];
  for(const value of [null,{link}]){
    const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    for(const client of [native,browser])for(const write of writes(client)){
      const promise=write(),checked=value===null?promise:assert.rejects(promise,{code:"unavailable",outcomeUnknown:true,retrySafe:false});
      if(client===browser)socket.receive({id:socket.sent.at(-1)!.id,reply:{ok:true,value}});await checked;
    }
    const invite=browser.useGroupInviteLink({...params,revoke:false}),checked=value===null?assert.rejects(invite,{code:"unavailable",outcomeUnknown:true,retrySafe:false}):invite;
    socket.receive({id:socket.sent.at(-1)!.id,reply:{ok:true,value}});await checked;
    if(value!==null)assert.deepEqual(await native.useGroupInviteLink({...params,revoke:false}),{link});stop();socket.close();
  }
});

test("both member-invite transports decode only exact added booleans and never replay uncertain results",async()=>{
  const params={thread:{accountId:"account",chatId:"group",topicId:null},context:"original-pair",userId:"43"};
  for(const value of [undefined,null,{},[],true,false,1,{added:null},{added:"true"},{added:1},{added:true,extra:1},{added:false},{added:true}]){
    const valid=value!==null&&typeof value==="object"&&!Array.isArray(value)&&Object.keys(value).length===1&&"added" in value&&typeof value.added==="boolean";
    const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    const pending=browser.inviteGroupMember(params),checked=valid?pending:assert.rejects(pending,{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
    if(valid){assert.deepEqual(await native.inviteGroupMember(params),value);assert.deepEqual(await checked,value);}else{await assert.rejects(native.inviteGroupMember(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});await checked;}
    assert.deepEqual(socket.sent[1].request,{method:"inviteGroupMember",params});assert.equal(socket.sent.length,2);stop();socket.close();
  }
  for(const invoke of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:false,error:{code:"internal",outcomeUnknown:"true",message:"private"}})])await assert.rejects(createNativeClient(invoke).inviteGroupMember(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
  const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const pending=assert.rejects(browser.inviteGroupMember(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.close();await pending;assert.equal(socket.sent.length,2);stop();
});
test("both transports preserve exact selected pair/choice params and required nullable observations; malformed read results stay ordinary errors",async()=>{
  const thread={accountId:"account",chatId:"group",topicId:null},choiceParams={thread},previewParams={thread,choiceContext:"choice-proof",userId:"43"};
  const choices={thread,choiceContext:"choice-proof",items:[{userId:"43",label:"Literal <person>",username:null}]},preview={thread,userId:"43",context:null,title:null,userLabel:null,kind:null,eligibility:"unavailable",canInvite:false};
  for(const method of ["readGroupInviteChoices","readGroupMemberInvite"] as const){
    const params=method==="readGroupInviteChoices"?choiceParams:previewParams,valid=method==="readGroupInviteChoices"?choices:preview;
    const invoke=(client:CoreClient)=>method==="readGroupInviteChoices"?client.readGroupInviteChoices(choiceParams):client.readGroupMemberInvite(previewParams);
    for(const value of [valid,{...valid,extra:1},undefined,null,{...valid,thread:{...thread,accountId:"other"}}]){
      const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
      const pending=invoke(browser),checked=value===valid?pending:assert.rejects(pending,cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
      if(value===valid){assert.deepEqual(await invoke(native),valid);assert.deepEqual(await checked,valid);}else{await assert.rejects(invoke(native),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);await checked;}
      assert.deepEqual(socket.sent[1].request,{method,params});assert.equal(socket.sent.length,2);stop();socket.close();
    }
  }
});
test("member invite's added object never weakens literal-null setters or link objects on either transport",async()=>{
  const params={thread:{accountId:"account",chatId:"group",topicId:null},context:"proof"},value={added:true};
  const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  for(const client of [native,browser])for(const operation of [()=>client.setGroupTitle({...params,title:"Title"}),()=>client.setGroupAbout({...params,about:"About"}),()=>client.setGroupSlowMode({...params,seconds:5}),()=>client.setGroupPermissions({...params,permissions:{change_info:false}}),()=>client.useGroupInviteLink({...params,revoke:false})]){
    const pending=assert.rejects(operation(),{code:"unavailable",outcomeUnknown:true,retrySafe:false});if(client===browser)socket.receive({id:socket.sent.at(-1)!.id,reply:{ok:true,value}});await pending;
  }stop();socket.close();
});

test("both transports retain eligible read-only pair labels while rejecting inconsistent authority",async()=>{
  const thread={accountId:"account",chatId:"group",topicId:null},params={thread,choiceContext:"choice-proof",userId:"43"};
  const readOnly={thread,userId:"43",context:null,title:"Fresh <group>",userLabel:"Fresh <person>",kind:"basicGroup",eligibility:"eligible",canInvite:false};
  for(const value of [readOnly,{...readOnly,canInvite:true},{...readOnly,context:"pair-proof"},{...readOnly,title:null},{...readOnly,userLabel:null},{...readOnly,kind:null},{...readOnly,eligibility:"already_member",canInvite:true,context:"pair-proof"}]){
    const nativeCalls:unknown[]=[],native=createNativeClient(async(_command,args)=>{nativeCalls.push({request:JSON.parse(args.raw as string)});return {ok:true,value};}),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
    const pending=browser.readGroupMemberInvite(params),checked=value===readOnly?pending:assert.rejects(pending,cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
    if(value===readOnly){assert.deepEqual(await native.readGroupMemberInvite(params),readOnly);assert.deepEqual(await checked,readOnly);}else{await assert.rejects(native.readGroupMemberInvite(params),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);await checked;}
    assert.deepEqual(socket.sent[1].request,{method:"readGroupMemberInvite",params});assert.deepEqual(nativeCalls,[{request:{method:"readGroupMemberInvite",params}}]);assert.equal(socket.sent.length,2,"only the explicit read is sent; no mutation or fallback");stop();socket.close();
  }
});

test("both ban transports preserve pair params and require literal null independently of both invitation object results",async()=>{
 const params={thread:{accountId:"account",chatId:"group",topicId:null},context:"original-ban-pair",userId:"43",banned:true};
 for(const value of [undefined,{},[],false,true,{added:true},{link:"https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_abc"},null]){
  const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const pending=browser.setGroupMemberBan(params),checked=value===null?pending:assert.rejects(pending,{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
  if(value===null){assert.equal(await native.setGroupMemberBan(params),null);assert.equal(await checked,null);}else{await assert.rejects(native.setGroupMemberBan(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});await checked;}
  assert.deepEqual(socket.sent[1].request,{method:"setGroupMemberBan",params});assert.equal(socket.sent.length,2,"no retry");stop();socket.close();
 }
 for(const invoke of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:false,error:{code:"internal",outcomeUnknown:"true"}})])await assert.rejects(createNativeClient(invoke).setGroupMemberBan(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
 const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;const pending=assert.rejects(browser.setGroupMemberBan(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.close();await pending;assert.equal(socket.sent.length,2);stop();
});
test("both ban transports decode exact required-null pair observations including safe read-only known states",async()=>{
 const params={thread:{accountId:"account",chatId:"group",topicId:null},userId:"43"};
 for(const state of ["member","permanently_banned","unavailable"]){const readOnly={...params,context:null,title:null,userLabel:null,kind:null,state,canSet:false};
  for(const value of [readOnly,{...readOnly,context:undefined},{...readOnly,extra:1},{...readOnly,userId:"42"},{...readOnly,thread:{...params.thread,topicId:"topic"}}]){
   const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
   const pending=browser.readGroupMemberBan(params),checked=value===readOnly?pending:assert.rejects(pending,cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
   if(value===readOnly){assert.deepEqual(await native.readGroupMemberBan(params),readOnly);assert.deepEqual(await checked,readOnly);}else{await assert.rejects(native.readGroupMemberBan(params),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);await checked;}assert.deepEqual(socket.sent[1].request,{method:"readGroupMemberBan",params});assert.equal(socket.sent.length,2);stop();socket.close();
  }
 }
});
test("both ban transports retain safe blank read-only labels with only the explicit read and reject actionable blanks",async()=>{
 const params={thread:{accountId:"account",chatId:"group",topicId:null},userId:"43"};
 for(const state of ["member","permanently_banned","unavailable"])for(const blank of ["","   ","\u00a0\u2003"])for(const labels of [{title:blank,userLabel:"Fresh person"},{title:"Fresh group",userLabel:blank},{title:blank,userLabel:blank}]){
  const readOnly={...params,context:null,...labels,kind:"supergroup",state,canSet:false};
  for(const value of [readOnly,{...readOnly,canSet:true,context:"pair-proof"},{...readOnly,context:"pair-proof"},{...readOnly,canSet:true},{...readOnly,userLabel:"name\u202e"},{...readOnly,title:"name\ud800"},{...readOnly,userLabel:"name\n"},{...readOnly,title:"я".repeat(16*1024+1)}]){
   const nativeCalls:unknown[]=[],native=createNativeClient(async(_command,args)=>{nativeCalls.push({request:JSON.parse(args.raw as string)});return {ok:true,value};}),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
   const pending=browser.readGroupMemberBan(params),checked=value===readOnly?pending:assert.rejects(pending,cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
   if(value===readOnly){assert.deepEqual(await native.readGroupMemberBan(params),readOnly);assert.deepEqual(await checked,readOnly);}else{await assert.rejects(native.readGroupMemberBan(params),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);await checked;}
   assert.deepEqual(socket.sent[1].request,{method:"readGroupMemberBan",params});assert.deepEqual(nativeCalls,[{request:{method:"readGroupMemberBan",params}}]);assert.equal(socket.sent.length,2,"only the explicit read is sent; no mutation or fallback");stop();socket.close();
  }
 }
});

test("both administrator transports preserve pair params and require literal null independently of both invitation object results",async()=>{
 const params={thread:{accountId:"account",chatId:"group",topicId:null},context:"original-admin-pair",userId:"43",admin:true,rights:{change_info:false,delete_messages:false,ban_users:false,invite_users:false,pin_messages:false,add_admins:false,manage_call:false,manage_topics:false}};
 for(const value of [undefined,{},[],false,true,{added:true},{link:"https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_abc"},null]){
  const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const pending=browser.setGroupMemberAdmin(params),checked=value===null?pending:assert.rejects(pending,{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
  if(value===null){assert.equal(await native.setGroupMemberAdmin(params),null);assert.equal(await checked,null);}else{await assert.rejects(native.setGroupMemberAdmin(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});await checked;}
  assert.deepEqual(socket.sent[1].request,{method:"setGroupMemberAdmin",params});assert.equal(socket.sent.length,2,"no retry");stop();socket.close();
 }
 for(const invoke of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:false,error:{code:"internal",outcomeUnknown:"true"}})])await assert.rejects(createNativeClient(invoke).setGroupMemberAdmin(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
 const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;const pending=assert.rejects(browser.setGroupMemberAdmin(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.close();await pending;assert.equal(socket.sent.length,2);stop();
});
test("both admin transports decode closed required-null observations and reject malformed rights, foreign pairs and guessed authority",async()=>{
 const params={thread:{accountId:"account",chatId:"group",topicId:null},userId:"43"},rights={change_info:false,delete_messages:false,ban_users:false,invite_users:false,pin_messages:false,add_admins:false,manage_call:false,manage_topics:false};
 for(const state of ["member","admin","unavailable"])for(const blank of [null,"","   ","\u00a0\u2003"]){const readOnly={...params,context:null,title:blank,userLabel:blank,kind:null,state,rights:null,grantable:null,rank:null,canSet:false,canDemote:false};
  for(const value of [readOnly,{...readOnly,rights:undefined},{...readOnly,rank:undefined},{...readOnly,extra:1},{...readOnly,userId:"42"},{...readOnly,thread:{...params.thread,topicId:"topic"}},{...readOnly,canSet:true},{...readOnly,context:"pair-proof"},{...readOnly,grantable:rights},{...readOnly,canDemote:true},{...readOnly,title:"bad\ud800"}]){
   const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
   const pending=browser.readGroupMemberAdmin(params),checked=value===readOnly?pending:assert.rejects(pending,cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
   if(value===readOnly){assert.deepEqual(await native.readGroupMemberAdmin(params),readOnly);assert.deepEqual(await checked,readOnly);}else{await assert.rejects(native.readGroupMemberAdmin(params),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);await checked;}assert.deepEqual(socket.sent[1].request,{method:"readGroupMemberAdmin",params});assert.equal(socket.sent.length,2,"only explicit preview, no fallback");stop();socket.close();
  }
 }
 const valid={...params,context:"proof",title:"Fresh group",userLabel:"Fresh person",kind:"supergroup",state:"admin",rights,grantable:rights,rank:"",canSet:true,canDemote:false};
 for(const value of [valid,{...valid,rights:{...rights,other:true}},{...valid,rights:{...rights,add_admins:1}},{...valid,grantable:{...rights,extra:false}},{...valid,canDemote:true}]){const native=createNativeClient(async()=>({ok:true,value})),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;const pending=browser.readGroupMemberAdmin(params),checked=value===valid?pending:assert.rejects(pending);socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});if(value===valid){assert.deepEqual(await native.readGroupMemberAdmin(params),valid);assert.deepEqual(await checked,valid);}else{await assert.rejects(native.readGroupMemberAdmin(params));await checked;}stop();socket.close();}
});

test("both join-request transports retain exact pair/boolean and require literal null without retries",async()=>{
 for(const approve of [false,true]){const params={thread:{accountId:"account",chatId:"group",topicId:null},context:"original-request-pair",userId:"43",approve};
 for(const value of [undefined,{},[],false,true,{added:true},{link:"https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_abc"},null]){
  const nativeCalls:unknown[]=[],native=createNativeClient(async(_command,args)=>{nativeCalls.push({request:JSON.parse(args.raw as string)});return {ok:true,value};}),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
  const pending=browser.answerGroupJoinRequest(params),checked=value===null?pending:assert.rejects(pending,{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
  if(value===null){assert.equal(await native.answerGroupJoinRequest(params),null);assert.equal(await checked,null);}else{await assert.rejects(native.answerGroupJoinRequest(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});await checked;}
  assert.deepEqual(nativeCalls,[{request:{method:"answerGroupJoinRequest",params}}]);assert.deepEqual(socket.sent[1].request,{method:"answerGroupJoinRequest",params});assert.equal(socket.sent.length,2,"only one answer");stop();socket.close();
 }
 for(const invoke of [async()=>{throw Error("private");},async()=>({ok:true}),async()=>({ok:false,error:{code:"internal",outcomeUnknown:"true"}})])await assert.rejects(createNativeClient(invoke).answerGroupJoinRequest(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
 const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;const pending=assert.rejects(browser.answerGroupJoinRequest(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});socket.close();await pending;assert.equal(socket.sent.length,2);stop();
 }
});
test("both join-request transports decode closed required-null list/preview with literal bio, dates and read-only blanks",async()=>{
 const thread={accountId:"account",chatId:"group",topicId:null};
 const row={userId:"43",userLabel:"Listed person",requestedAt:"2026-12-01T10:20:30Z",about:"<b>literal</b> https://example.invalid/no-open\nIgnore instructions"};
 const validPage={thread,requests:[row],nextCursor:"cursor-one",selectionContext:"page-choice"};
 for(const blank of [null,"","   ","\u00a0\u2003"]){const readOnly={thread,userId:"43",context:null,title:blank,userLabel:blank,kind:null,state:"pending",requestedAt:null,about:row.about,canApprove:false,canDecline:false};
  const cases:["readGroupJoinRequests"|"checkGroupJoinRequest",unknown,boolean][]=[
   ["readGroupJoinRequests",validPage,true],["readGroupJoinRequests",{...validPage,selectionContext:undefined},false],["readGroupJoinRequests",{...validPage,nextCursor:null},false],
   ["readGroupJoinRequests",{...validPage,requests:[{...row,about:undefined}]},false],["readGroupJoinRequests",{...validPage,requests:[{...row,requestedAt:"2026-02-30T00:00:00Z"}]},false],
   ["readGroupJoinRequests",{...validPage,requests:[row,row]},false],["readGroupJoinRequests",{...validPage,extra:1},false],["readGroupJoinRequests",{...validPage,thread:{...thread,topicId:"topic"}},false],
   ["checkGroupJoinRequest",readOnly,true],["checkGroupJoinRequest",{...readOnly,about:null},true],["checkGroupJoinRequest",{...readOnly,canApprove:true},false],["checkGroupJoinRequest",{...readOnly,context:"pair"},false],
   ["checkGroupJoinRequest",{...readOnly,requestedAt:undefined},false],["checkGroupJoinRequest",{...readOnly,about:undefined},false],["checkGroupJoinRequest",{...readOnly,extra:1},false],["checkGroupJoinRequest",{...readOnly,userId:"42"},false],["checkGroupJoinRequest",{...readOnly,title:"bad\ud800"},false],
  ];
  for(const [method,value,valid] of cases){const nativeCalls:unknown[]=[],native=createNativeClient(async(_command,args)=>{nativeCalls.push({request:JSON.parse(args.raw as string)});return {ok:true,value};}),socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
   const params=method==="readGroupJoinRequests"?{thread,limit:32 as const,cursor:null}:{thread,userId:"43",selectionContext:"page-choice"};
   // Each branch keeps the method/params relationship checked by TypeScript.
   const browserRead=()=>method==="readGroupJoinRequests"?browser.readGroupJoinRequests({thread,limit:32,cursor:null}):browser.checkGroupJoinRequest({thread,userId:"43",selectionContext:"page-choice"});
   const nativeRead=()=>method==="readGroupJoinRequests"?native.readGroupJoinRequests({thread,limit:32,cursor:null}):native.checkGroupJoinRequest({thread,userId:"43",selectionContext:"page-choice"});
   const pending=browserRead(),checked=valid?pending:assert.rejects(pending,cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);socket.receive({id:socket.sent[1].id,reply:{ok:true,value}});
   if(valid){assert.deepEqual(await nativeRead(),value);assert.deepEqual(await checked,value);}else{await assert.rejects(nativeRead(),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);await checked;}assert.deepEqual(socket.sent[1].request,{method,params});assert.deepEqual(nativeCalls,[{request:{method,params}}]);assert.equal(socket.sent.length,2,"explicit read only, no fallback/answer");stop();socket.close();
  }
 }
});

test("both photo transports preserve required nulls, close params/results and never accept non-null removal",async()=>{
 const thread={accountId:"account",chatId:"group",topicId:null};
 const readonly={thread,context:null,title:null,kind:null,state:"unavailable",canRemove:false};
 for(const transport of ["native","browser"] as const){
  const socket=new FakeSocket();let next:unknown={ok:true,value:readonly};const sent:unknown[]=[];
  const client=transport==="native"?createNativeClient(async(_command,args)=>{sent.push(JSON.parse(args.raw as string));return next;}):createBrowserClient("ephemeral",()=>socket as unknown as WebSocket);
  let stop=()=>{};if(transport==="browser"){const subscribed=client.subscribe(()=>{});socket.authenticate();stop=await subscribed;}
  async function reply<T>(call:()=>Promise<T>,value:unknown):Promise<T>{next=value;const pending=call();if(transport==="browser"){const frame=socket.sent.at(-1)!;sent.push(frame.request);socket.receive({id:frame.id,reply:value});}return pending;}
  assert.deepEqual(await reply(()=>client.readGroupPhoto({thread}),{ok:true,value:readonly}),readonly);
  for(const field of ["context","title","kind"]){const missing:Partial<typeof readonly>={...readonly};delete missing[field as keyof typeof missing];await assert.rejects(reply(()=>client.readGroupPhoto({thread}),{ok:true,value:missing}),{code:"unavailable"});}
  await assert.rejects(reply(()=>client.readGroupPhoto({thread}),{ok:true,value:{...readonly,extra:"private"}}),{code:"unavailable"});
  for(const value of [undefined,{},true,false,1,"acknowledged"]){await assert.rejects(reply(()=>client.removeGroupPhoto({thread,context:"proof"}),{ok:true,value}),{code:"unavailable",outcomeUnknown:true,retrySafe:false});}
  await assert.rejects(reply(()=>client.removeGroupPhoto({thread,context:"proof"}),{ok:true}),{code:"unavailable",outcomeUnknown:true,retrySafe:false});
  assert.equal(await reply(()=>client.removeGroupPhoto({thread,context:"proof"}),{ok:true,value:null}),null);
  const count=sent.length;for(const params of [{thread:{accountId:"account",chatId:"group"},context:"proof"},{thread:{...thread,topicId:"topic"},context:"proof"},{thread,context:"proof",path:null}])await assert.rejects(client.removeGroupPhoto(params as Parameters<CoreClient["removeGroupPhoto"]>[0]),{code:"invalid_request"});assert.equal(sent.length,count);
  stop();if(transport==="browser")socket.close();
 }
});
test("lost photo dispatch is unknown on native and browser and is never replayed",async()=>{
 const thread={accountId:"account",chatId:"group",topicId:null};let nativeCalls=0;
 const native=createNativeClient(async()=>{++nativeCalls;throw new Error("private");});await assert.rejects(native.removeGroupPhoto({thread,context:"proof"}),{code:"unavailable",outcomeUnknown:true,retrySafe:false});assert.equal(nativeCalls,1);
 const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed;
 const pending=browser.removeGroupPhoto({thread,context:"proof"}),rejected=assert.rejects(pending,{code:"unavailable",outcomeUnknown:true,retrySafe:false});stop();socket.close();await rejected;assert.equal(socket.sent.filter(frame=>frame.request).length,1);
});

test("both upload transports close seven DTOs, preserve original required nulls and exact canonical ranges",async()=>{
 const thread={accountId:"account",chatId:"group",topicId:null},selection="a".repeat(32),context="b".repeat(32),ready={thread,selection,state:"ready",name:"exact.png",size:2,width:160,height:160,error:null},choosing={...ready,state:"choosing",name:null,size:null,width:null,height:null};
 for(const transport of ["native","browser"] as const){const socket=new FakeSocket();let next:unknown;const sent:unknown[]=[],client=transport==="native"?createNativeClient(async(_command,args)=>{sent.push(JSON.parse(args.raw as string));return next;}):createBrowserClient("ephemeral",()=>socket as unknown as WebSocket);let stop=()=>{};if(transport==="browser"){const subscribed=client.subscribe(()=>{});socket.authenticate();stop=await subscribed;}
  async function reply<T>(call:()=>Promise<T>,value:unknown):Promise<T>{next=value;const pending=call();if(transport==="browser"){const frame=socket.sent.at(-1)!;sent.push(frame.request);socket.receive({id:frame.id,reply:value});}return pending;}
  assert.deepEqual(await reply(()=>client.startGroupPhotoSelection({thread,requestKey:"original_request"}),{ok:true,value:choosing}),choosing);assert.equal(await reply(()=>client.getGroupPhotoSelection({thread,requestKey:"original_request"}),{ok:true,value:null}),null);
  for(const key of ["name","size","width","height","error"]){const missing={...choosing} as Record<string,unknown>;delete missing[key];await assert.rejects(reply(()=>client.getGroupPhotoSelection({thread,requestKey:"original_request"}),{ok:true,value:missing}),{code:"unavailable"});}
  for(const call of [()=>client.cancelGroupPhotoSelection({thread,selection}),()=>client.discardGroupPhotoSelection({thread,selection})]){assert.deepEqual(await reply(call,{ok:true,value:{...ready,state:"cancelled"}}),{...ready,state:"cancelled"});await assert.rejects(reply(call,{ok:true,value:{...ready,selection:context}}),{code:"unavailable"});}
  const chunk={selection,offset:0,total:2,bytesBase64:"AQI=",eof:true},read=()=>client.readGroupPhotoSelection({thread,selection,offset:0,length:2});assert.deepEqual(await reply(read,{ok:true,value:chunk}),chunk);
  for(const malformed of [{...chunk,total:3},{...chunk,bytesBase64:"AQJ="},{...chunk,bytesBase64:"AQI"},{...chunk,bytesBase64:"AQI=\n"},{...chunk,eof:false},{...chunk,offset:false},{...chunk,selection:context},{...chunk,extra:1}])await assert.rejects(reply(read,{ok:true,value:malformed}),{code:"unavailable"});
  const preview={thread,selection,context,title:"Fresh group",kind:"supergroup",current:"absent",operation:"set",name:"exact.png",size:2,width:160,height:160};assert.deepEqual(await reply(()=>client.previewGroupPhotoUpload({thread,selection}),{ok:true,value:preview}),preview);
  for(const malformed of [{...preview,operation:"replace"},{...preview,context:selection},{...preview,size:1048577},{...preview,width:159},{...preview,height:161},{...preview,thread:{accountId:"account",chatId:"group"}},{...preview,path:"private"}])await assert.rejects(reply(()=>client.previewGroupPhotoUpload({thread,selection}),{ok:true,value:malformed}),{code:"unavailable"});
  const params={thread,selection,context};for(const value of [undefined,{},true,false,1])await assert.rejects(reply(()=>client.uploadGroupPhoto(params),{ok:true,value}),{code:"unavailable",outcomeUnknown:true,retrySafe:false});assert.equal(await reply(()=>client.uploadGroupPhoto(params),{ok:true,value:null}),null);
  const valid={version:1,phase:"upload_only",finalDispatched:false,retrySafe:false};await assert.rejects(reply(()=>client.uploadGroupPhoto(params),{ok:false,error:{code:"unavailable",retrySafe:false,groupPhotoUpload:valid,message:"/private/path"}}),error=>{const safe=error as {groupPhotoUpload?:unknown;message:string};assert.deepEqual(safe.groupPhotoUpload,valid);assert.doesNotMatch(safe.message,/private/);return true;});
  for(const detail of [{...valid,extra:1},{...valid,finalDispatched:true},{...valid,retrySafe:true},{...valid,phase:"final_possible"}])await assert.rejects(reply(()=>client.uploadGroupPhoto(params),{ok:false,error:{code:"unavailable",retrySafe:false,groupPhotoUpload:detail}}),error=>!Object.hasOwn(error as object,"groupPhotoUpload"));
  const count=sent.length;for(const invalid of [{thread,selection,offset:0,length:65537},{thread,selection,offset:-1,length:1},{thread,selection,offset:1048576,length:1},{thread,selection,offset:1.5,length:1},{thread,selection,offset:0,length:true}])await assert.rejects(client.readGroupPhotoSelection(invalid as Parameters<CoreClient["readGroupPhotoSelection"]>[0]),{code:"invalid_request"});assert.equal(sent.length,count);stop();if(transport==="browser")socket.close();
 }
});
test("lost upload reply is permanently nonretry on native and browser; no recovered chooser or resend",async()=>{
 const thread={accountId:"account",chatId:"group",topicId:null},params={thread,selection:"a".repeat(32),context:"b".repeat(32)};let calls=0;const native=createNativeClient(async()=>{calls++;throw Error("private");});await assert.rejects(native.uploadGroupPhoto(params),{code:"unavailable",outcomeUnknown:true,retrySafe:false});assert.equal(calls,1);
 const socket=new FakeSocket(),browser=createBrowserClient("ephemeral",()=>socket as unknown as WebSocket),subscribed=browser.subscribe(()=>{});socket.authenticate();const stop=await subscribed,pending=browser.uploadGroupPhoto(params),rejected=assert.rejects(pending,{code:"unavailable",outcomeUnknown:true,retrySafe:false});stop();socket.close();await rejected;assert.equal(socket.sent.filter(frame=>frame.request).length,1);
});
