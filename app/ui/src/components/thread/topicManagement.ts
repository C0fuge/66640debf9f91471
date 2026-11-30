import type { AccountSummary, CoreClient, PluginSummary, ThreadKey, TopicPatch, TopicSummary } from "../../core";
import { outcomeUnknown } from "./actions";
import { failureCode, failureText, threadId } from "./shared";
import { validTopic } from "./topics";

export const topicColors = [0x6fb9f0, 0xffd67e, 0xcb86db, 0x8eee98, 0xff93b2, 0xfb6f5f] as const;
export function validTopicId(value: unknown): value is string {
  return typeof value === "string" && /^[1-9]\d{0,9}$/.test(value) && BigInt(value) <= 2147483647n;
}
export function validTopicTitle(value: string) {
  if (!value.trim() || new TextEncoder().encode(value).length > 128) return false;
  for (let index = 0; index < value.length; ++index) {
    const unit = value.charCodeAt(index);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = value.charCodeAt(++index); if (!(next >= 0xdc00 && next <= 0xdfff)) return false;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) return false;
  }
  return true;
}
const tokenValid = (value: unknown): value is string => typeof value === "string" && value.length > 0 && new TextEncoder().encode(value).length <= 4096;
export type TopicAction = { kind: "create"; title: string; color: number }
  | { kind: "edit"; topic: TopicSummary; patch: TopicPatch } | { kind: "pin"; topic: TopicSummary; pinned: boolean };
function validAction(action: TopicAction, parent: ThreadKey) {
  if (parent.topicId !== null) return false;
  if (action.kind === "create") return validTopicTitle(action.title) && topicColors.some(color => color === action.color);
  if (!validTopic(action.topic, parent) || !validTopicId(action.topic.thread.topicId)) return false;
  if (action.kind === "pin") return typeof action.pinned === "boolean";
  const keys = Object.keys(action.patch);
  return keys.length === 1 && (keys[0] === "title" ? typeof action.patch.title === "string" && validTopicTitle(action.patch.title)
    : keys[0] === "closed" ? typeof action.patch.closed === "boolean"
      : keys[0] === "hidden" && action.topic.thread.topicId === "1" && typeof action.patch.hidden === "boolean");
}
export function topicWriteAccess(client: CoreClient, account: AccountSummary | null | undefined, plugin: PluginSummary | null | undefined, remote: boolean) {
  const live = remote && account?.enabled === true && account.phase === "running" && account.state === "connected" && !account.reconnecting && plugin?.phase === "running";
  const has = (cap: string) => { const value = plugin?.capabilities?.[cap]; return value === true || !!value && typeof value === "object" && !Array.isArray(value); };
  return { create: live && has("topics.manage") && typeof client.createChatTopic === "function",
    edit: live && has("topics.manage") && typeof client.editChatTopic === "function",
    pin: live && has("topics.pin") && typeof client.pinChatTopic === "function" };
}
interface ManagementState {
  title: string; color: number; rename: Record<string, string>; busy: boolean; notice: string;
  unknownCreate: boolean; unknownTitle: string | null; separateIntent: boolean;
  submitted: TopicAction | null; result: { kind: TopicAction["kind"]; topic: TopicSummary } | null;
}
export class TopicManagement {
  private state: ManagementState = { title: "", color: topicColors[0], rename: {}, busy: false, notice: "", unknownCreate: false,
    unknownTitle: null, separateIntent: false, submitted: null, result: null };
  private epoch = 0;
  private resultCurrent: (() => boolean) | null = null;
  private listeners = new Set<() => void>();
  constructor(private client: CoreClient, private parent: ThreadKey) {}
  snapshot = () => this.state;
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };
  private update(change: Partial<ManagementState>) { this.state = { ...this.state, ...change }; this.listeners.forEach(listener => listener()); }
  editDraft(change: { title?: string; color?: number }) { if (!this.state.busy) this.update({ ...change, result: null }); }
  renameDraft(id: string, title: string) { if (!this.state.busy) this.update({ rename: { ...this.state.rename, [id]: title }, result: null }); }
  separateCreation() { if (!this.state.busy && this.state.unknownCreate) this.update({ separateIntent: true, result: null }); }
  // A receipt is valid only within this mounted scope epoch. Keep the actual
  // pending admission and its uncertain origin, never resurrect an old Open.
  invalidate() {
    ++this.epoch; this.resultCurrent = null;
    const pendingCreate = this.state.busy && this.state.submitted?.kind === "create" ? this.state.submitted : null;
    this.update({ result: null, notice: "", ...(pendingCreate ? { unknownCreate: true, unknownTitle: pendingCreate.title, separateIntent: false } : {}) });
  }
  resultForOpen() { return this.state.result && this.resultCurrent?.() ? this.state.result.topic : null; }
  private staleCreate(submitted: TopicAction) {
    if (submitted.kind === "create") this.update({ unknownCreate: true, unknownTitle: submitted.title, separateIntent: false });
  }
  async perform(action: TopicAction, context: string, consume: () => boolean, current: () => boolean) {
    if (this.state.busy || !tokenValid(context) || !validAction(action, this.parent) || !current()
      || action.kind === "create" && this.state.unknownCreate && !this.state.separateIntent || !consume()) return;
    const submitted = structuredClone(action), original = ++this.epoch;
    this.update({ busy: true, submitted, result: null, notice: "", separateIntent: false });
    try {
      const topic = submitted.kind === "create" ? await this.client.createChatTopic({ thread: this.parent, title: submitted.title, iconColor: submitted.color, actionContext: context })
        : submitted.kind === "edit" ? await this.client.editChatTopic({ thread: submitted.topic.thread, patch: submitted.patch, actionContext: context })
          : await this.client.pinChatTopic({ thread: submitted.topic.thread, pinned: submitted.pinned, actionContext: context });
      if (original !== this.epoch || !current()) { this.staleCreate(submitted); return; }
      const exactId = submitted.kind === "create" ? undefined : submitted.topic.thread.topicId!;
      if (!validTopic(topic, this.parent, exactId) || !validTopicId(topic.thread.topicId) || topic.isGeneral !== (topic.thread.topicId === "1")
        || submitted.kind === "create" && (topic.thread.topicId === "1" || topic.title !== submitted.title || topic.iconColor !== submitted.color)
        || submitted.kind === "pin" && topic.pinned !== submitted.pinned
        || submitted.kind === "edit" && Object.entries(submitted.patch).some(([key, value]) => topic[key as "title" | "closed" | "hidden"] !== value)) throw { code: "unavailable", outcomeUnknown: true };
      this.resultCurrent = current;
      this.update({ result: { kind: submitted.kind, topic: structuredClone(topic) }, notice: "Topic action confirmed. Reload remote topics before another action.",
        ...(submitted.kind === "create" ? { unknownCreate: false, unknownTitle: null } : {}) });
    } catch (cause) {
      if (original !== this.epoch || !current()) { this.staleCreate(submitted); return; }
      const unknown = outcomeUnknown(cause) || failureCode(cause) === "unavailable" || failureCode(cause) === undefined;
      this.update({ result: null, notice: unknown ? "The topic action may have completed. Reload remote topics to inspect their current state." : failureText(cause),
        ...(submitted.kind === "create" && unknown ? { unknownCreate: true, unknownTitle: submitted.title } : {}) });
    } finally { this.update({ busy: false }); }
  }
}
const ledgers = new WeakMap<CoreClient, Map<string, TopicManagement>>();
export function topicManagementFor(client: CoreClient, parent: ThreadKey) {
  let values = ledgers.get(client); if (!values) { values = new Map(); ledgers.set(client, values); }
  const key = threadId(parent); let value = values.get(key);
  if (!value) { value = new TopicManagement(client, structuredClone(parent)); values.set(key, value); }
  return value;
}
