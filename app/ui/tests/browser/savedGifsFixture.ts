import type { AccountSummary, CachedMediaDescriptor, CachedMediaSource, CoreChange, CoreClient, CoreRequest, PluginSummary } from "../../src/core";
import { blobMediaSource, validMediaResource } from "../../src/core/mediaSource";
import { savedGifListLimit, type SavedGifSelection, type SavedGifs } from "../../src/core/savedGifs";

// Synthetic testsrc2 H.264 and its first PNG frame. Only the renderer and
// adapter-owned Blob lifecycle are exercised here.
const files = {
  thumbnail: new URL("./fixtures/saved-gif.png", import.meta.url),
  clip: new URL("./fixtures/saved-gif.mp4", import.meta.url),
};

export function savedGifsFixture(plugin: PluginSummary, accounts: AccountSummary[], listeners: Set<(event: CoreChange) => void>) {
  const calls: CoreRequest[] = [], closes: string[] = [];
  const proofs = new Map<string, SavedGifs>();
  const live = new Map<string, {blob: Blob; descriptor: CachedMediaDescriptor}>();
  const resources = new Map<string, {resource: CachedMediaSource; descriptor: CachedMediaDescriptor}>();
  let serial = 0, enabled = false, sourceCalls = 0, attachedCloses = 0;
  let nextList: "one" | "empty" | "full" = "one";
  let nextHold: "descriptor" | "source" | null = null;
  let originalPluginId = plugin.pluginId, originalCapability = plugin.capabilities?.gifs;
  let originalAccountPlugins: string[] = [];
  let originalSource: CoreClient["cachedMediaSource"];
  let release: (() => void) | undefined;
  const token = () => `feed${(++serial).toString(16).padStart(28, "0")}`;

  function checkpoint() {
    return new Promise<void>(resolve => { release = resolve; });
  }

  return {
    async list({accountId}: {accountId: string}): Promise<SavedGifs> {
      if (!enabled) throw Error("Unexpected saved GIF read");
      calls.push({method:"listSavedGifs", params:{accountId}});
      const count = nextList === "full" ? savedGifListLimit : nextList === "one" ? 1 : 0;
      nextList = "one";
      const gifs = Array.from({length: count}, () => ({id:token(), width:32, height:24, duration:1, mime:"video/mp4" as const}));
      const view = {context:token(), gifs};
      proofs.set(accountId, view);
      return structuredClone(view);
    },
    async open(params: SavedGifSelection): Promise<CachedMediaDescriptor> {
      const proof = proofs.get(params.accountId);
      if (!enabled || proof?.context !== params.context || !proof.gifs.some(gif => gif.id === params.gifId)) throw Error("Unexpected GIF selection");
      calls.push({method:"openSavedGif", params:{...params}});
      const response = await fetch(files[params.mode]);
      if (!response.ok) throw Error("Saved GIF fixture unavailable");
      const mime = params.mode === "thumbnail" ? "image/png" : "video/mp4";
      const blob = new Blob([await response.arrayBuffer()], {type:mime});
      const descriptor: CachedMediaDescriptor = {sessionId:token(), kind:params.mode === "thumbnail" ? "image" : "video", mime, byteLength:String(blob.size)};
      live.set(descriptor.sessionId, {blob, descriptor});
      if (nextHold === "descriptor") { nextHold = null; await checkpoint(); }
      return descriptor;
    },
    close(sessionId: string) {
      if (!sessionId.startsWith("feed")) return false;
      closes.push(sessionId);
      const url = resources.get(sessionId)?.resource.url;
      if (url && [...document.querySelectorAll("img,video")].some(element => element.getAttribute("src") === url)) ++attachedCloses;
      live.delete(sessionId);
      return true;
    },
    enable(value: boolean, client: CoreClient) {
      if (value === enabled) return;
      if (value) {
        originalPluginId = plugin.pluginId;
        originalCapability = plugin.capabilities?.gifs;
        originalAccountPlugins = accounts.map(account => account.pluginId);
        originalSource = client.cachedMediaSource;
        plugin.pluginId = "telegram";
        plugin.capabilities!.gifs = true;
        for (const account of accounts) account.pluginId = plugin.pluginId;
        client.cachedMediaSource = async descriptor => {
          const entry = live.get(descriptor.sessionId);
          if (!entry) throw Error("Unexpected saved GIF source");
          ++sourceCalls;
          if (nextHold === "source") { nextHold = null; await checkpoint(); }
          const resource = blobMediaSource(descriptor, entry.blob);
          resources.set(descriptor.sessionId, {resource, descriptor});
          return resource;
        };
      } else {
        plugin.pluginId = originalPluginId;
        if (originalCapability === undefined) delete plugin.capabilities!.gifs;
        else plugin.capabilities!.gifs = originalCapability;
        accounts.forEach((account, index) => { account.pluginId = originalAccountPlugins[index]; });
        if (originalSource) client.cachedMediaSource = originalSource;
        else delete client.cachedMediaSource;
        proofs.clear();
        nextList = "one";
        nextHold = null;
      }
      enabled = value;
      listeners.forEach(listener => listener({kind:"inventory"}));
    },
    nextList(value: typeof nextList) { nextList = value; },
    hold(value: Exclude<typeof nextHold, null>) { nextHold = value; },
    release() { const resume = release; release = undefined; resume?.(); },
    state() {
      return {
        calls: structuredClone(calls), closes: [...closes], live: [...live.keys()], sourceCalls, attachedCloses,
        disposed: [...resources.values()].filter(({resource, descriptor}) => !validMediaResource(resource, descriptor)).length,
      };
    },
  };
}
