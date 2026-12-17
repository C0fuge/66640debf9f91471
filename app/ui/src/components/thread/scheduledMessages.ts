import type { CoreClient, ScheduledMessagesView, ScheduledRow, ThreadKey } from "../../core";
import { scheduledTime, telegramScheduledId, validSchedulePlan, whenOnlineScheduledTime } from "../../core/textSchedule";
import { outcomeUnknown } from "./actions";
import { failureCode, failureText, threadId } from "./shared";

const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);
const exact = (value: Record<string, unknown>, keys: string[]) => Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
const nullableText = (value: unknown) => value === null || typeof value === "string";
const rowKeys = ["scheduledId", "scheduledAt", "text", "mediaKind", "unsupportedReason", "canManage"];
export const canEditScheduledRow = (row: ScheduledRow) => row.canEdit ?? row.canManage;
export { scheduledTime, whenOnlineScheduledTime };
export function scheduledText(value: string) {
  if (!value.length || [...value].length > 4096) return false;
  for (let i = 0; i < value.length; ++i) {
    const unit = value.charCodeAt(i);
    if (unit >= 0xd800 && unit <= 0xdbff) { const next = value.charCodeAt(++i); if (!(next >= 0xdc00 && next <= 0xdfff)) return false; }
    else if (unit >= 0xdc00 && unit <= 0xdfff) return false;
  }
  return true;
}
export function validScheduledView(value: unknown, thread: ThreadKey): value is ScheduledMessagesView {
  if (!object(value) || !exact(value, ["thread", "items", "coverage", "actionContext"]) || !object(value.thread)
    || !exact(value.thread, ["accountId", "chatId", "topicId"]) || threadId(value.thread as unknown as ThreadKey) !== threadId(thread)
    || value.coverage !== "complete" || !Array.isArray(value.items) || value.items.length > 128
    || !(value.actionContext === null || typeof value.actionContext === "string" && value.actionContext.length > 0 && new TextEncoder().encode(value.actionContext).length <= 4096)) return false;
  try { if (new TextEncoder().encode(JSON.stringify(value)).length > 128 * 1024) return false; } catch { return false; }
  const seen = new Set<string>();
  return value.items.every(row => {
    if (!object(row) || !(exact(row, rowKeys) || exact(row, [...rowKeys, "canEdit"]) && typeof row.canEdit === "boolean")
      || !telegramScheduledId(row.scheduledId) || seen.has(row.scheduledId) || !(row.scheduledAt === null || row.scheduledAt === whenOnlineScheduledTime || scheduledTime(row.scheduledAt))
      || !nullableText(row.text) || !nullableText(row.mediaKind) || !(row.unsupportedReason === null || row.unsupportedReason === "unsupportedMessage" || row.unsupportedReason === "unavailableTime")
      || typeof row.canManage !== "boolean") return false;
    if (row.scheduledAt === whenOnlineScheduledTime
      && (row.canEdit !== false || thread.topicId !== null || !/^[1-9]\d{0,18}$/.test(thread.chatId)
        || BigInt(thread.chatId) > 9223372036854775807n
        || row.canManage && (row.mediaKind === null ? typeof row.text !== "string" || row.text.length === 0
          : row.mediaKind !== "photo" && row.mediaKind !== "document"))) return false;
    const editable = row.canEdit ?? row.canManage, hasText = typeof row.text === "string" && scheduledText(row.text);
    if ((editable || row.canManage) && (row.scheduledAt === null || row.unsupportedReason !== null)
      || editable && (!hasText || row.mediaKind !== null)
      || row.canManage && row.mediaKind === null && typeof row.text !== "string") return false;
    seen.add(row.scheduledId); return true;
  });
}
export function localScheduledTime(time: string) {
  const date = new Date(Number(time)), pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}
export function parseScheduledTime(local: string): string | null {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?$/.test(local)) return null;
  const time = new Date(local).getTime(), value = String(time);
  return scheduledTime(value) && localScheduledTime(value) === (local.length === 16 ? `${local}:00` : local) ? value : null;
}
export type ScheduledAction = { kind: "edit"; text: string | null; scheduleAt: string | null } | { kind: "delete" | "sendNow" };
interface State { busy: boolean; items: readonly ScheduledRow[]; loaded: boolean; selectedId: string; text: string; localTime: string; notice: string; unknown: boolean; }
interface AccountWork { busy: boolean; managers: Set<ScheduledMessages>; }
const ledgers = new WeakMap<CoreClient, Map<string, { work: AccountWork; views: Map<string, ScheduledMessages> }>>();
const unknownNotice = "The scheduled action may have completed. Refresh only shows the current queue; disappearance does not confirm delivery. No retry is performed.";
export class ScheduledMessages {
  private state: State = { busy: false, items: [], loaded: false, selectedId: "", text: "", localTime: "", notice: "", unknown: false };
  private epoch = 0; private proof: string | null = null; private expiresAt = 0;
  private listeners = new Set<() => void>();
  constructor(private client: CoreClient, private thread: ThreadKey, private work: AccountWork = { busy: false, managers: new Set() }) { this.state.busy = work.busy; work.managers.add(this); }
  snapshot = () => this.state;
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };
  private update(patch: Partial<State>) { this.state = { ...this.state, ...patch }; this.listeners.forEach(listener => listener()); }
  private busy(value: boolean) { this.work.busy = value; this.work.managers.forEach(manager => manager.update({ busy: value })); }
  invalidate = () => { this.work.managers.forEach(manager => { ++manager.epoch; manager.proof = null; manager.update({ items: [], loaded: false, selectedId: "", notice: "Refresh the scheduled queue before selecting an action." }); }); };
  select(id: string) {
    if (this.work.busy) return;
    const row = this.state.items.find(item => item.scheduledId === id);
    this.update({ selectedId: row?.scheduledId ?? "", text: row?.text ?? "", localTime: row?.scheduledAt && row.scheduledAt !== whenOnlineScheduledTime ? localScheduledTime(row.scheduledAt) : "" });
  }
  draft(patch: { text?: string; localTime?: string }) { if (!this.work.busy) this.update(patch); }
  selected() { return this.state.items.find(row => row.scheduledId === this.state.selectedId) ?? null; }
  canAct(kind: ScheduledAction["kind"]) {
    const row = this.selected();
    return !!row && !this.work.busy && this.proof !== null && Date.now() < this.expiresAt
      && (kind === "edit" ? canEditScheduledRow(row) : row.canManage);
  }
  edit(): Extract<ScheduledAction, { kind: "edit" }> | null {
    const row = this.selected(); if (!row || !canEditScheduledRow(row) || row.text === null || row.scheduledAt === null) return null;
    const text = this.state.text === row.text ? null : this.state.text;
    const scheduleAt = this.state.localTime === localScheduledTime(row.scheduledAt) ? null : parseScheduledTime(this.state.localTime);
    if (text !== null && !scheduledText(text) || scheduleAt === null && this.state.localTime !== localScheduledTime(row.scheduledAt)
      || scheduleAt !== null && !validSchedulePlan(scheduleAt) || text === null && scheduleAt === null) return null;
    return { kind: "edit", text, scheduleAt };
  }
  async refresh(current: () => boolean) {
    if (this.work.busy || !current()) return;
    this.busy(true); this.invalidate(); const epoch = this.epoch;
    this.update({ notice: "" });
    try {
      const view = await this.client.listScheduledMessages({ thread: structuredClone(this.thread) });
      if (epoch !== this.epoch || !current()) return;
      if (!validScheduledView(view, this.thread)) throw { code: "internal" };
      this.proof = view.actionContext; this.expiresAt = Date.now() + 5 * 60000;
      this.update({ items: Object.freeze(view.items.map(row => Object.freeze(structuredClone(row)))), loaded: true });
    } catch (cause) { if (epoch === this.epoch && current()) this.update({ notice: failureText(cause) }); }
    finally { this.busy(false); }
  }
  async perform(action: ScheduledAction, current: () => boolean) {
    if (!this.canAct(action.kind) || !current()) return;
    if (action.kind === "edit" && JSON.stringify(action) !== JSON.stringify(this.edit())) return;
    const selection = { scheduledId: this.state.selectedId, actionContext: this.proof! }, submitted = structuredClone(action);
    // Consume every account observation before calling the actual mutation. The
    // same work slot remains held through unmount, cancellation and A→B→A.
    this.busy(true); this.invalidate(); const epoch = this.epoch; this.update({ notice: "" });
    try {
      const params = { thread: structuredClone(this.thread), selection };
      const result = submitted.kind === "edit" ? await this.client.editScheduledMessage({ ...params, text: submitted.text, scheduleAt: submitted.scheduleAt })
        : submitted.kind === "delete" ? await this.client.deleteScheduledMessage(params) : await this.client.sendScheduledMessageNow(params);
      if (epoch !== this.epoch || !current() || result !== null) { this.update({ unknown: true }); return; }
      this.update({ notice: "Scheduled action confirmed. Refresh before another action." });
    } catch (cause) {
      if (epoch !== this.epoch || !current() || outcomeUnknown(cause) || failureCode(cause) === "unavailable" || failureCode(cause) === undefined) this.update({ unknown: true });
      else this.update({ notice: failureText(cause) });
    } finally { this.busy(false); }
  }
}
export { unknownNotice as scheduledUnknownNotice };
export function scheduledMessagesFor(client: CoreClient, thread: ThreadKey) {
  let accounts = ledgers.get(client); if (!accounts) { accounts = new Map(); ledgers.set(client, accounts); }
  let account = accounts.get(thread.accountId);
  if (!account) { account = { work: { busy: false, managers: new Set() }, views: new Map() }; accounts.set(thread.accountId, account); }
  const key = threadId(thread); let view = account.views.get(key);
  if (!view) { view = new ScheduledMessages(client, structuredClone(thread), account.work); account.views.set(key, view); }
  return view;
}
