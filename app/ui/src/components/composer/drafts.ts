import type { CoreClient, Message, OutboxItem, ReplyOwnerContext, TextEntity, ThreadKey } from "../../core";
import { draftBoundary, isComposerDraft, type ComposerDraftReply } from "../../core/composerDraft";
import { creationUsername } from "../../core/groupCreate";
import { isScheduledFileOutboxItem, validSchedulePlan, validTextAcceptance } from "../../core/textSchedule";
import { failureCode, failureText, threadId } from "../thread/shared";
import { outcomeUnknown } from "../thread/actions";
import { notifyLocalHistory } from "../thread/historySignal";

interface Draft {
  reply: ComposerDraftReply | null;
  replyMessageId: string | null;
  entities: TextEntity[];
  revision: number;
  text: string;
  pending: boolean;
  uncertain: "checking" | "unverified" | "review" | null;
  uncertainSilent: boolean;
  scheduleStatus: { phase: "pending" | "accepted" | "unknown"; scheduleAt: string } | null;
  error: string | null;
  outboxPhase: "updating" | "reload" | "reconcile" | null;
  outboxNotice: string | null;
  storage: "loading" | "saving" | "failed" | "conflict" | null;
  syncError: boolean;
}

export class DraftEntry {
  private state: Draft = { reply: null, replyMessageId: null, entities: [], revision: 0, text: "", pending: false,
    uncertain: null, uncertainSilent: false, scheduleStatus: null, error: null, outboxPhase: null, outboxNotice: null, storage: null, syncError: false };
  private readonly listeners = new Set<() => void>();
  private savedRevision: string | null = null;
  private cleanEdit = 0;
  private refreshing = false;
  private refreshQueued = false;
  private scheduleEpoch = 0;
  private writing = false;
  private writeQueued = false;
  private syncEnabled = false;
  private syncing = false;
  private syncRevision: string | null = null;
  private syncTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly client?: CoreClient, private readonly thread?: ThreadKey) {
    if (client?.getComposerDraft && client.saveComposerDraft) this.state.storage = "loading";
  }

  snapshot = () => this.state;
  fileScheduleReplySource = () => {
    const { reply, replyMessageId, storage } = this.state;
    return { reply, replyMessageId, pending: this.refreshing || this.refreshQueued || storage === "loading"
      || replyMessageId !== null && (storage === "failed" || storage === "conflict") };
  };
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  update(change: Partial<Draft>) {
    if (change.scheduleStatus?.phase === "pending") ++this.scheduleEpoch;
    const editableContent = "text" in change || "reply" in change || "entities" in change;
    const edited = editableContent && (this.state.text.length > 0 || (change.text?.length ?? 0) > 0
      || this.state.replyMessageId !== null && this.state.reply === null);
    const reply = "reply" in change ? { replyMessageId: change.reply?.messageId ?? null } : {};
    this.publish({ ...(editableContent && this.state.scheduleStatus?.phase === "accepted" ? { scheduleStatus: null } : {}),
      ...change, ...reply, ...(change.uncertain === null ? { uncertainSilent: false } : {}),
      revision: this.state.revision + (edited ? 1 : 0) });
    if (edited) this.queueSave();
    if (change.pending === false || change.uncertain === null || change.scheduleStatus === null) this.runDeferredRefresh();
  }

  private publish(change: Partial<Draft>) {
    this.state = { ...this.state, ...change };
    this.listeners.forEach(listener => listener());
  }

  // Read only from the current Core and adopt only if no uncommitted edit exists.
  async refresh(keepEdits = false) {
    if (!this.client?.getComposerDraft || !this.client.saveComposerDraft || !this.thread) return;
    if (this.refreshing || this.writing || this.state.pending || this.state.uncertain || this.state.scheduleStatus?.phase === "unknown") {
      this.refreshQueued = true;
      return;
    }
    if (this.state.revision !== this.cleanEdit && !keepEdits && this.savedRevision !== null) return;
    this.refreshing = true;
    const revision = this.state.revision;
    const scheduleEpoch = this.scheduleEpoch;
    try {
      const current = await this.client.getComposerDraft({ thread: this.thread });
      if (scheduleEpoch !== this.scheduleEpoch) { this.refreshQueued = true; return; }
      if (!isComposerDraft(current, this.thread)) throw { code: "unavailable" };
      this.savedRevision = current.revision;
      if (!keepEdits && revision === this.state.revision && revision === this.cleanEdit) {
        this.publish({ text: current.text, entities: current.entities, reply: current.reply,
          replyMessageId: current.replyMessageId, storage: null });
      } else {
        // A fresh revision permits the user's explicit "keep my edits" action.
        // A spontaneous remote notification can never choose that for them.
        this.publish({ storage: keepEdits ? null : "conflict" });
      }
    } catch {
      if (scheduleEpoch === this.scheduleEpoch) this.publish({ storage: "failed" });
    } finally {
      this.refreshing = false;
      if (keepEdits && this.state.storage === null) this.queueSave();
      this.runDeferredRefresh();
    }
  }

  private runDeferredRefresh() {
    if (this.refreshQueued) {
      this.refreshQueued = false;
      void this.refresh();
    }
  }

  private queueSave() {
    if (!this.client?.saveComposerDraft || !this.thread || this.writeQueued || this.writing || this.refreshing
      || this.state.storage === "failed" || this.state.storage === "conflict") return;
    this.writeQueued = true;
    queueMicrotask(() => { this.writeQueued = false; void this.save(); });
  }

  private async save() {
    if (!this.client?.saveComposerDraft || !this.thread || this.writing || this.refreshing
      || !this.savedRevision || this.cleanEdit === this.state.revision) return;
    const { text, entities, reply, replyMessageId, revision } = this.state;
    const replyTo = reply && { messageId: reply.messageId, rowKey: reply.rowKey, ownerContext: reply.ownerContext };
    this.writing = true;
    this.publish({ storage: "saving" });
    try {
      const stored = await this.client.saveComposerDraft({
        thread: this.thread, expectedRevision: this.savedRevision,
        edit: { text, entities, replyMessageId, replyTo },
      });
      if (!isComposerDraft(stored, this.thread) || stored.text !== text) throw { code: "unavailable" };
      this.cleanEdit = revision;
      this.savedRevision = stored.revision;
      this.syncRevision = stored.revision;
      this.publish({ storage: null, syncError: false });
    } catch (cause) {
      this.publish({ storage: failureCode(cause) === "conflict" ? "conflict" : "failed" });
    } finally {
      this.writing = false;
      if (this.state.storage === null) {
        if (this.cleanEdit !== this.state.revision) this.queueSave();
        else this.scheduleSync();
      }
      this.runDeferredRefresh();
    }
  }

  retryStorage() {
    void this.refresh(this.cleanEdit !== this.state.revision);
  }

  configureSync(enabled: boolean) {
    this.syncEnabled = enabled;
    if (enabled) this.scheduleSync();
    else if (this.syncTimer !== null) { clearTimeout(this.syncTimer); this.syncTimer = null; }
  }

  private scheduleSync() {
    if (!this.client?.syncComposerDraft || !this.thread || !this.syncEnabled || this.syncing || !this.syncRevision) return;
    if (this.syncTimer !== null) clearTimeout(this.syncTimer);
    this.syncTimer = setTimeout(() => { this.syncTimer = null; void this.sync(); }, 600);
  }

  private async sync() {
    if (!this.client?.syncComposerDraft || !this.thread || !this.syncEnabled || this.syncing || !this.syncRevision
      || this.state.revision !== this.cleanEdit || this.state.pending || this.state.uncertain) return;
    const revision = this.syncRevision;
    this.syncRevision = null;
    this.syncing = true;
    try {
      const result = await this.client.syncComposerDraft({ thread: this.thread, expectedRevision: revision });
      if (result !== null) throw { code: "unavailable" };
      this.publish({ syncError: false });
    } catch {
      this.publish({ syncError: true });
    } finally {
      this.syncing = false;
      this.scheduleSync();
    }
  }

  retrySync() {
    if (this.state.revision === this.cleanEdit) {
      this.syncRevision = this.savedRevision;
      this.scheduleSync();
    }
  }
}

export function replySelection(thread: ThreadKey, message: Message, context: ReplyOwnerContext | null | undefined) {
  if (!context || context.accountId !== thread.accountId || typeof context.sessionId !== "string"
    || typeof context.contextToken !== "string" || !/^[a-f0-9]{32}$/.test(context.sessionId)
    || !/^[a-f0-9]{32}$/.test(context.contextToken) || message.topicId !== thread.topicId
    || message.deleted || message.messageId.startsWith("local:") || !message.messageId
    || !/^[1-9]\d{0,18}$/.test(message.rowKey) || ["sending", "failed"].includes(message.delivery ?? "")) return null;
  // Match restored drafts: a plain-text preview cannot conceal individual spans.
  const text = message.entities?.some(entity => entity?.type === "spoiler") ? null : message.text;
  const preview = text || message.mediaKind;
  return { messageId: message.messageId, rowKey: message.rowKey, ownerContext: context,
    preview: (preview || "Message").slice(0, 180),
    previewLabel: preview ? null : "Message" as const };
}

const stores = new WeakMap<CoreClient, Map<string, DraftEntry>>();

export function draftFor(client: CoreClient, thread: ThreadKey) {
  let drafts = stores.get(client);
  if (!drafts) { drafts = new Map(); stores.set(client, drafts); }
  const key = threadId(thread);
  let draft = drafts.get(key);
  if (!draft) { draft = new DraftEntry(client, thread); drafts.set(key, draft); }
  return draft;
}

type Recover = () => Promise<void>;

export type ScheduledDraft = Pick<Draft, "revision" | "text" | "entities" | "reply" | "replyMessageId">;

export function captureScheduledDraft(entry: DraftEntry): ScheduledDraft {
  const { revision, text, entities, reply, replyMessageId } = entry.snapshot();
  return structuredClone({ revision, text, entities, reply, replyMessageId });
}

export function currentScheduledDraft(entry: DraftEntry, reviewed: ScheduledDraft) {
  const { revision, text, entities, reply, replyMessageId } = entry.snapshot();
  return revision === reviewed.revision && text === reviewed.text && replyMessageId === reviewed.replyMessageId
    && JSON.stringify(entities) === JSON.stringify(reviewed.entities) && JSON.stringify(reply) === JSON.stringify(reviewed.reply);
}

function textRequest(thread: ThreadKey, { text, entities, reply }: ScheduledDraft) {
  const replyTo = reply ? { messageId: reply.messageId, rowKey: reply.rowKey, ownerContext: reply.ownerContext } : undefined;
  return { thread, text, ...(entities.length ? { entities } : {}), ...(replyTo ? { replyTo } : {}) };
}

export async function checkAcceptance(entry: DraftEntry, client: CoreClient, thread: ThreadKey) {
  if (entry.snapshot().uncertain === "checking") return;
  entry.update({ uncertain: "checking", error: null });
  try {
    await Promise.all([
      client.listOutbox({ thread }),
      client.history({ thread, window: { kind: "latest" }, limit: 50 }),
    ]);
    notifyLocalHistory(client, thread);
    entry.update({ uncertain: "review" });
  } catch (cause) {
    entry.update({ uncertain: "unverified", error: failureText(cause) });
  }
}

// The entry, destination and body belong to this invocation even if the user
// switches conversations or the composer is unmounted before the reply arrives.
export async function sendDraft(entry: DraftEntry, client: CoreClient, thread: ThreadKey,
  recover: Recover, duplicateConfirmed = false, mode?: "silent") {
  const draft = entry.snapshot();
  const { text, reply, replyMessageId, revision, pending, uncertain, uncertainSilent, outboxPhase, scheduleStatus } = draft;
  if (outboxPhase === "reconcile") return;
  if (pending || scheduleStatus?.phase === "unknown" || !text.trim() || replyMessageId !== null && reply === null
    || (uncertain && (uncertainSilent || !(duplicateConfirmed && uncertain === "review")))) return;
  entry.update({ pending: true, uncertain: null, error: null });
  try {
    const acceptance = await client.enqueueText({ ...textRequest(thread, draft), ...(mode === "silent" ? { silent: true } : {}) });
    if (!validTextAcceptance(acceptance, thread)) throw { code: "unavailable", outcomeUnknown: true };
    if (entry.snapshot().revision === revision) entry.update({ text: "", entities: [], reply: null });
  } catch (cause) {
    const code = failureCode(cause);
    if (outcomeUnknown(cause) || code === "unavailable" || code === undefined) {
      if (mode === "silent") entry.update({ uncertain: "unverified", uncertainSilent: true });
      await recover();
    } else {
      entry.update({ error: mode === "silent" && code === "unsupported"
        ? "Silent text is unavailable in this conversation. Your draft was kept." : failureText(cause) });
    }
  } finally {
    entry.update({ pending: false });
  }
}

export async function sendScheduledDraft(entry: DraftEntry, client: CoreClient, thread: ThreadKey, reviewed: ScheduledDraft, scheduleAt: string) {
  const draft = entry.snapshot();
  if (draft.pending || draft.uncertain || draft.outboxPhase || draft.scheduleStatus?.phase === "unknown"
    || !reviewed.text.trim() || reviewed.replyMessageId !== null && reviewed.reply === null
    || !currentScheduledDraft(entry, reviewed) || !validSchedulePlan(scheduleAt)) return;
  const input = { ...textRequest({ ...thread }, reviewed), scheduleAt };
  entry.update({ pending: true, scheduleStatus: { phase: "pending", scheduleAt }, error: null });
  try {
    const acceptance = await client.enqueueText(input);
    if (!validTextAcceptance(acceptance, input.thread, scheduleAt) || acceptance.outcomeUnknown) {
      throw { code: "unavailable", outcomeUnknown: true };
    }
    if (acceptance.state === "failed" || acceptance.state === "cancelled") {
      entry.update({ scheduleStatus: null, error: "Could not schedule the message. Your draft was kept.", outboxPhase: "reload" });
      return;
    }
    entry.update({ ...(currentScheduledDraft(entry, reviewed) ? { text: "", entities: [], reply: null } : {}),
      scheduleStatus: { phase: "accepted", scheduleAt }, outboxPhase: "reload" });
  } catch (cause) {
    const code = failureCode(cause);
    if (outcomeUnknown(cause) || code === undefined || code === "unavailable") {
      entry.update({ scheduleStatus: { phase: "unknown", scheduleAt } });
    } else {
      entry.update({ scheduleStatus: null, error: "Could not schedule the message. Your draft was kept." });
    }
  } finally { entry.update({ pending: false }); }
}

const draftFormatting = [
  ["bold", "Bold", "b", false], ["italic", "Italic", "i", false], ["underline", "Underline", "u", false],
  ["strikethrough", "Strikethrough", "x", true], ["code", "Monospace", "m", true], ["spoiler", "Spoiler", "p", true],
] as const;
export type DraftFormatting = typeof draftFormatting[number][0];
export function supportedDraftFormatting(capability: unknown) {
  return capability === true ? draftFormatting : draftFormatting.filter(([style]) =>
    capability !== null && typeof capability === "object" && "types" in capability
      && Array.isArray(capability.types) && capability.types.includes(style));
}

export function toggleDraftFormatting(text: string, original: TextEntity[], type: DraftFormatting, start: number, end: number) {
  if (start >= end || !draftBoundary(text, start) || !draftBoundary(text, end)) return null;
  const related = original.filter(span => span.type === type && span.offset < end && span.offset + span.length > start);
  const entities = original.filter(span => !related.includes(span));
  if (related.some(span => span.offset <= start && span.offset + span.length >= end)) {
    for (const span of related) {
      if (span.offset < start) entities.push({ ...span, length: start - span.offset });
      if (span.offset + span.length > end) entities.push({ ...span, offset: end, length: span.offset + span.length - end });
    }
  } else {
    const offset = Math.min(start, ...related.map(span => span.offset));
    const finish = Math.max(end, ...related.map(span => span.offset + span.length));
    entities.push({ type, offset, length: finish - offset });
  }
  return entities.length <= 256 ? entities : original;
}

/** Project entity offsets through one contiguous textarea replacement. */
export function editDraftEntities(previous: string, next: string, entities: TextEntity[]): TextEntity[] {
  let start = 0;
  while (start < previous.length && start < next.length && previous[start] === next[start]) start++;
  while (start > 0 && (!draftBoundary(previous, start) || !draftBoundary(next, start))) start--;
  let end = previous.length, nextEnd = next.length;
  while (end > start && nextEnd > start && previous[end - 1] === next[nextEnd - 1]) { end--; nextEnd--; }
  while (!draftBoundary(previous, end) || !draftBoundary(next, nextEnd)) { end++; nextEnd++; }
  return replaceDraftEntities(entities, start, end, nextEnd - start).filter(span => {
    if (span.type !== "mention") return true;
    const finish = span.offset + span.length;
    const handle = next.slice(span.offset, finish);
    // An edit immediately outside a mention can join the original handle to
    // adjacent text without touching its offsets (e.g. deleting a space).
    return handle.startsWith("@") && creationUsername(handle.slice(1))
      && !/[\p{L}\p{M}\p{N}_@]$/u.test(next.slice(Math.max(0, span.offset - 2), span.offset))
      && !/^[\p{L}\p{M}\p{N}_@]/u.test(next.slice(finish, finish + 2));
  });
}

const editableFormatting = new Set(["bold", "italic", "underline", "strike", "strikethrough", "spoiler", "code", "pre", "blockquote"]);

export function replaceDraftEntities(entities: readonly TextEntity[], start: number, end: number, length: number, inherit = false) {
  const delta = length - (end - start);
  return entities.flatMap(span => {
    const finish = span.offset + span.length;
    if (finish <= start) return [span];
    if (span.offset >= end) return [{ ...span, offset: span.offset + delta }];
    const formatted = editableFormatting.has(span.type);
    // A mention must continue to refer to the originally selected text.
    if (span.type === "mention" || span.type === "mention_name" || inherit && !formatted) return [];
    if (span.offset < start && finish > end || inherit && span.offset <= start && finish >= end) {
      return [{ ...span, length: span.length + delta }];
    }
    if (!formatted) return [];
    if (span.offset < start) return [{ ...span, length: start - span.offset }];
    if (finish > end) return [{ ...span, offset: start + length, length: finish - end }];
    return [];
  });
}

export function supportsOutboxRetry(item: OutboxItem) {
  return item.kind === "sendText" && item.scheduleAt === undefined && item.retryAllowed !== false;
}

export async function changeOutbox(entry: DraftEntry, client: CoreClient, item: OutboxItem,
  action: "cancel" | "retry", confirmed: boolean) {
  if (action === "retry" && !supportsOutboxRetry(item)) throw { code: "unsupported" };
  if (action === "cancel" && isScheduledFileOutboxItem(item)) throw { code: "unsupported" };
  if (entry.snapshot().outboxPhase || (action === "retry" && item.outcomeUnknown && !confirmed)) return;
  entry.update({ outboxPhase: "updating", outboxNotice: null });
  try {
    const target = { thread: item.thread, id: item.id };
    if (action === "retry") await client.retryOutbox(target);
    else await client.cancelOutbox(target);
    entry.update({ outboxPhase: "reload" });
  } catch (cause) {
    const code = failureCode(cause);
    const ambiguous = outcomeUnknown(cause) || code === "unavailable" || !code;
    entry.update({
      outboxPhase: ambiguous ? "reconcile" : "reload",
      outboxNotice: ambiguous ? "The action could not be confirmed. Check the current outbox state." : failureText(cause),
    });
  }
}
