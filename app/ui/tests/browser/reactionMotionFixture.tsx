import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import type { CachedMediaDescriptor, CoreChange, CoreClient } from "../../src/core";
import { blobMediaSource, reactionAnimationMime } from "../../src/core/mediaSource";
import { ReactionEffect, type EffectTarget } from "../../src/components/thread/ReactionEffect";
import { defaultChatAppearance } from "../../src/preferences/appearance";
import { defaultPreferencesView } from "../../src/preferences/model";
import { PreferencesProvider } from "../../src/preferences/PreferencesProvider";
import "../../src/styles.css";

const animation = { w: 128, h: 32, fr: 20, ip: 1, op: 9, layers: [{
  ty: 4, ks: { p: { a: 1, k: [{ t: 1, s: [0, 0] }, { t: 9, s: [100, 0] }] } },
  shapes: [
    { ty: "el", p: { k: [14, 16] }, s: { k: [24, 24] } },
    { ty: "fl", c: { k: [1, 0, 0, 1] } },
  ],
}] };
const bytes = new Blob([JSON.stringify(animation)], { type: reactionAnimationMime });
const target: EffectTarget = { thread: { accountId: "fixture", chatId: "fixture", topicId: null },
  messageId: "1", sessionId: "fixture", contextToken: "fixture", key: { kind: "emoji", emoji: "❤️" } };
const listeners = new Set<(change: CoreChange) => void>();
let preferences = defaultPreferencesView();
let opened = 0, closed = 0;
const fakeClient = {
  async subscribe(listener: (change: CoreChange) => void) {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  },
  async getAppPreferences() { return preferences; },
  async openMessageReactionEffect(): Promise<CachedMediaDescriptor> {
    return { sessionId: (++opened).toString(16).padStart(32, "0"), kind: "animation",
      mime: bytes.type, byteLength: String(bytes.size) };
  },
  async cachedMediaSource(descriptor: CachedMediaDescriptor) { return blobMediaSource(descriptor, bytes); },
  async closeCachedMedia() { closed++; return null; },
} satisfies Partial<CoreClient>;
const client = fakeClient as unknown as CoreClient;

Object.assign(window, { reactionMotionFixture: {
  duration(animationDuration: number) {
    preferences = { revision: String(Number(preferences.revision) + 1), preferences: {
      ...preferences.preferences, appearance: { ...defaultChatAppearance, animationDuration },
    } };
    listeners.forEach(listener => listener({ kind: "preferences" }));
  },
  sessions: () => ({ opened, closed }),
} });

function Fixture() {
  const [open, setOpen] = useState(false);
  return <PreferencesProvider client={client}>
    <button type="button" onClick={() => setOpen(true)}>Open effect</button>
    {open && <ReactionEffect client={client} target={target} available close={() => setOpen(false)} />}
  </PreferencesProvider>;
}

createRoot(document.getElementById("root")!).render(<StrictMode><Fixture /></StrictMode>);
