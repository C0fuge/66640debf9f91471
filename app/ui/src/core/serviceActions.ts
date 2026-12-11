import { closed } from "./groupCreate";
import { pinnedAccount } from "./pinnedOrder";

const kinds = [
  "joined", "left", "pinned", "title_changed", "photo_changed", "photo_removed", "created", "call",
  "ttl_changed", "topic_created", "topic_edited", "history_cleared", "contact_joined", "screenshot", "other",
] as const;
export type ServiceActionKind = typeof kinds[number];
export interface ServiceAction {
  kind: ServiceActionKind;
  actorName?: string;
  fromSelf?: true;
  title?: string;
  memberChange?: "added" | "removed";
  durationSeconds?: number;
  video?: true;
  missed?: true;
  pinTargetMessageId?: string;
}

const serviceKeys = ["actorName", "fromSelf", "title", "memberChange", "durationSeconds", "video", "missed", "pinTargetMessageId"];
const titleKinds = ["title_changed", "created", "topic_created", "topic_edited"];
function serviceKind(value: unknown): value is ServiceActionKind {
  return typeof value === "string" && kinds.some(kind => kind === value);
}
export function serviceDescription(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= 512 && [...value].length <= 256
    && !/[\uD800-\uDFFF]|[\u0000-\u001f\u007f-\u009f]|^[\p{White_Space}\uFEFF]|[\p{White_Space}\uFEFF]$/u.test(value);
}

export function servicePinTarget(value: unknown): value is string {
  return pinnedAccount(value) && !value.startsWith("local:");
}

export function validServiceAction(value: unknown, preview = false): value is ServiceAction {
  const keys = ["kind", ...serviceKeys.filter(key => value !== null && typeof value === "object" && Object.hasOwn(value, key))];
  if (!closed(value, keys) || !serviceKind(value.kind)) return false;
  const kind = value.kind;
  return (!Object.hasOwn(value, "actorName") || serviceDescription(value.actorName))
    && (!Object.hasOwn(value, "fromSelf") || value.fromSelf === true && !Object.hasOwn(value, "actorName"))
    && (!Object.hasOwn(value, "title") || titleKinds.includes(kind) && serviceDescription(value.title))
    && (!Object.hasOwn(value, "memberChange") || kind === "joined" && value.memberChange === "added" || kind === "left" && value.memberChange === "removed")
    && (!Object.hasOwn(value, "durationSeconds") || kind === "call" && typeof value.durationSeconds === "number"
      && Number.isSafeInteger(value.durationSeconds) && value.durationSeconds > 0 && value.durationSeconds <= 86400)
    && (!Object.hasOwn(value, "video") || kind === "call" && value.video === true)
    && (!Object.hasOwn(value, "missed") || kind === "call" && value.missed === true)
    && (!Object.hasOwn(value, "pinTargetMessageId") || !preview && kind === "pinned"
      && servicePinTarget(value.pinTargetMessageId));
}

export function legacyServiceAction(kind: unknown, actor: unknown): ServiceAction | null {
  if (typeof kind !== "string" || !kind.startsWith("action:")) return null;
  const literal = kind.slice(7);
  const name = typeof actor === "string" && actor.length <= 1024 ? actor.replace(/[\p{White_Space}\uFEFF]+/gu, " ").trim() : null;
  return { kind: serviceKind(literal) ? literal : "other", ...(serviceDescription(name) ? { actorName: name } : {}) };
}
