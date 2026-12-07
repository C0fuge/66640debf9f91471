import assert from "node:assert/strict";
import { test } from "node:test";
import {
  blobMediaSource, disposeMediaResource, emojiAnimationMime, reactionAnimationMime,
  readCachedAnimation, validReactionEffectDescriptor,
} from "../src/core/mediaSource";

test("only the correct live adapter-owned source can read its animation bytes", async () => {
  const blob = new Blob(['{"layers":[]}'], {type:reactionAnimationMime});
  const descriptor = {sessionId:"0123456789abcdef0123456789abcdef", kind:"animation" as const,
    mime:reactionAnimationMime, byteLength:String(blob.size)};
  assert(validReactionEffectDescriptor(descriptor));
  assert(!validReactionEffectDescriptor({...descriptor, mime:"application/json"}));
  assert(!validReactionEffectDescriptor({...descriptor, byteLength:"2097153"}));
  const source = blobMediaSource(descriptor, blob);
  assert.deepEqual(await readCachedAnimation(source,reactionAnimationMime), {layers:[]});
  await assert.rejects(readCachedAnimation(source,emojiAnimationMime));
  await assert.rejects(readCachedAnimation({...source},reactionAnimationMime));
  disposeMediaResource(source);
  await assert.rejects(readCachedAnimation(source,reactionAnimationMime));
});
