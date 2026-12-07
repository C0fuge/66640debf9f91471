import assert from "node:assert/strict";
import test from "node:test";
import type { CachedMediaDescriptor, CachedMediaSource, CoreClient, CoreRequest } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { nativeImageSource, validMediaResource } from "../src/core/mediaSource";
import { validSavedGifDescriptor, validSavedGifSelection, validSavedGifs, type SavedGif, type SavedGifs } from "../src/core/savedGifs";
import { savedGifViewer } from "../src/components/accounts/savedGifs";

const accountId = "synthetic";
const gif: SavedGif = {id:"a".repeat(32), width:240, height:180, duration:3, mime:"video/mp4"};
const list: SavedGifs = {context:"b".repeat(32), gifs:[gif]};
const thumbnail: CachedMediaDescriptor = {sessionId:"c".repeat(32), kind:"image", mime:"image/jpeg", byteLength:"24"};
const clip: CachedMediaDescriptor = {sessionId:"d".repeat(32), kind:"video", mime:"video/mp4", byteLength:"24"};
const selection = {accountId, context:list.context, gifId:gif.id, mode:"thumbnail" as const};
const available = () => true;
const stub = (value: Partial<CoreClient>) => value as CoreClient;

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return {promise, resolve};
}

test("saved GIF wire uses opaque tokens, closed fields and bounded finite metadata", () => {
  assert.equal(validSavedGifs(list), true);
  assert.equal(validSavedGifs({...list, gifs:[]}), true);
  assert.equal(validSavedGifs({...list, gifs:[gif, gif]}), false);
  assert.equal(validSavedGifs({...list, gifs:new Array(101).fill(gif)}), false);
  for (const change of [{id:"17"}, {width:4097}, {height:0}, {duration:3.5}, {duration:3601}, {mime:"video/webm"}, {path:"/private"}]) {
    assert.equal(validSavedGifs({...list, gifs:[{...gif, ...change}]}), false);
  }
  assert.equal(validSavedGifs({...list, context:null}), false);
  assert.equal(validSavedGifSelection(selection), true);
  assert.equal(validSavedGifSelection({...selection, mode:"search"}), false);
  assert.equal(validSavedGifSelection({...selection, path:"/private"}), false);
  assert.equal(validSavedGifDescriptor(thumbnail, "thumbnail"), true);
  assert.equal(validSavedGifDescriptor(clip, "clip"), true);
  assert.equal(validSavedGifDescriptor({...thumbnail, byteLength:"2097153"}, "thumbnail"), false);
  assert.equal(validSavedGifDescriptor({...clip, byteLength:"16777217"}, "clip"), false);
  assert.equal(validSavedGifDescriptor(clip, "thumbnail"), false);
  assert.equal(validSavedGifDescriptor(thumbnail, "clip"), false);
  assert.equal(validSavedGifDescriptor({...clip, historyGeneration:null}, "clip"), false);
  assert.equal(validSavedGifDescriptor({...clip, mime:"video/webm"}, "clip"), false);
});

test("transport rejects malformed GIF replies and releases only the original session", async () => {
  const calls: CoreRequest[] = [];
  const client = createClient(async request => {
    calls.push(request);
    if (request.method === "listSavedGifs") return JSON.stringify({ok:true, value:list});
    if (request.method === "openSavedGif") return {ok:true, value:{...thumbnail, path:"/private"}};
    return {ok:true, value:null};
  }, async () => () => {});

  assert.deepEqual(await client.listSavedGifs({accountId}), list);
  await assert.rejects(client.openSavedGif({...selection, mode:"send"} as never));
  await assert.rejects(client.openSavedGif(selection), cause => {
    assert.doesNotMatch(JSON.stringify(cause), /private/);
    return true;
  });
  assert.deepEqual(calls, [
    {method:"listSavedGifs", params:{accountId}},
    {method:"openSavedGif", params:selection},
    {method:"closeCachedMedia", params:{sessionId:thumbnail.sessionId}},
  ]);
});

test("opening and refreshing require explicit intent, and a refresh closes the attached resource before loading", async () => {
  const sequence: unknown[] = [];
  const resource = nativeImageSource(thumbnail);
  const viewer = savedGifViewer(stub({
    listSavedGifs: async params => { sequence.push(params); return list; },
    openSavedGif: async value => { sequence.push(value); return thumbnail; },
    cachedMediaSource: async () => resource,
    closeCachedMedia: async ({sessionId}) => { sequence.push(sessionId); return null; },
  }), accountId, () => { if (validMediaResource(resource, thumbnail) && sequence.length >= 2) sequence.push("detach"); });

  await viewer.load(() => false);
  await viewer.open(gif, "thumbnail", available);
  assert.deepEqual(sequence, []);
  await viewer.load(available);
  await viewer.open(gif, "thumbnail", available);
  assert.deepEqual(sequence, [{accountId}]);
  const original = viewer.snapshot().list!.gifs[0];
  await viewer.open(original, "thumbnail", available);
  assert.equal(viewer.source(), resource.url);
  await viewer.load(available);
  assert.equal(viewer.source(), null);
  assert.equal(validMediaResource(resource, thumbnail), false);
  await viewer.open(original, "thumbnail", available);
  viewer.invalidate();
  assert.deepEqual(sequence, [{accountId}, selection, "detach", thumbnail.sessionId, {accountId}]);
});

test("stale list, descriptor and materialized source cannot reappear after invalidation", async () => {
  const listed = deferred<SavedGifs>(), opened = deferred<CachedMediaDescriptor>();
  const source = deferred<CachedMediaSource>(), startingSource = deferred<void>();
  const closed: string[] = [];
  let readCount = 0, openCount = 0, sourceCount = 0;
  const viewer = savedGifViewer(stub({
    listSavedGifs: () => ++readCount === 1 ? listed.promise : Promise.resolve(list),
    openSavedGif: () => ++openCount === 1 ? opened.promise : Promise.resolve(thumbnail),
    cachedMediaSource: () => { ++sourceCount; startingSource.resolve(); return source.promise; },
    closeCachedMedia: async ({sessionId}) => { closed.push(sessionId); return null; },
  }), accountId, () => {});

  const staleList = viewer.load(available);
  viewer.invalidate();
  listed.resolve(list);
  await staleList;
  assert.equal(viewer.snapshot().list, null);

  await viewer.load(available);
  const staleMedia = viewer.open(viewer.snapshot().list!.gifs[0], "clip", available);
  viewer.invalidate();
  opened.resolve(clip);
  await staleMedia;
  assert.deepEqual(closed, [clip.sessionId]);
  assert.equal(sourceCount, 0);

  await viewer.load(available);
  const staleSource = viewer.open(viewer.snapshot().list!.gifs[0], "thumbnail", available);
  await startingSource.promise;
  viewer.invalidate();
  const resource = nativeImageSource(thumbnail);
  source.resolve(resource);
  await staleSource;
  assert.equal(validMediaResource(resource, thumbnail), false);
  assert.equal(viewer.source(), null);
  assert.deepEqual(closed, [clip.sessionId, thumbnail.sessionId]);
});
