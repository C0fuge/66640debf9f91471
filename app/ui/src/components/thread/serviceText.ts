import type { ChatSummary } from "../../core";
import { legacyServiceAction, serviceDescription, validServiceAction, type ServiceAction, type ServiceActionKind } from "../../core/serviceActions";
import type { MessageKey, MessageParams } from "../../i18n";

const labels: Record<ServiceActionKind, MessageKey> = {
  joined: "{name} joined the group",
  left: "{name} left the group",
  pinned: "{name} pinned a message",
  title_changed: "{name} changed the group name",
  photo_changed: "{name} changed the group photo",
  photo_removed: "{name} removed the group photo",
  created: "{name} created the group",
  call: "Call",
  ttl_changed: "{name} changed the auto-delete timer",
  topic_created: "{name} created a topic",
  topic_edited: "{name} edited a topic",
  history_cleared: "History cleared",
  contact_joined: "{name} joined",
  screenshot: "{name} took a screenshot",
  other: "Service message",
};
const ownLabels: Partial<Record<ServiceActionKind, MessageKey>> = {
  joined: "You joined the group", left: "You left the group", pinned: "You pinned a message",
  title_changed: "You changed the group name", photo_changed: "You changed the group photo",
  photo_removed: "You removed the group photo", created: "You created the group",
  ttl_changed: "You changed the auto-delete timer", topic_created: "You created a topic",
  topic_edited: "You edited a topic", contact_joined: "You joined", screenshot: "You took a screenshot",
};
type Translate = (key: MessageKey, params?: MessageParams) => string;

export function serviceText(action: ServiceAction, t: Translate, fallbackActor?: string | null, direction?: "in" | "out") {
  const outgoing = action.fromSelf || direction === "out";
  const name = outgoing ? t("You") : action.actorName || (serviceDescription(fallbackActor) ? fallbackActor : t("Someone"));
  const params = { name, title: action.title ?? "" };
  if (action.kind === "call") {
    const label = action.missed ? t(action.video ? "Missed video call" : "Missed call")
      : outgoing ? t(action.video ? "Outgoing video call" : "Outgoing call")
      : direction === "in" || action.video || action.durationSeconds !== undefined
        ? t(action.video ? "Incoming video call" : "Incoming call") : t("Call");
    const seconds = action.durationSeconds;
    if (!seconds) return label;
    const duration = [Math.floor(seconds / 60), seconds % 60].map(value => String(value).padStart(2, "0")).join(":");
    return t("{call} ({duration})", { call: label, duration });
  }
  if (action.kind === "joined" && action.memberChange === "added") return t(outgoing ? "You added a member" : "{name} added a member", params);
  if (action.kind === "left" && action.memberChange === "removed") return t(outgoing ? "You removed a member" : "{name} removed a member", params);
  if (action.title) {
    switch (action.kind) {
      case "title_changed": return t(outgoing ? "You changed the group name to «{title}»" : "{name} changed the group name to «{title}»", params);
      case "created": return t(outgoing ? "You created the group «{title}»" : "{name} created the group «{title}»", params);
      case "topic_created": return t(outgoing ? "You created the topic «{title}»" : "{name} created the topic «{title}»", params);
      case "topic_edited": return t(outgoing ? "You edited the topic «{title}»" : "{name} edited the topic «{title}»", params);
    }
  }
  return t((outgoing && ownLabels[action.kind]) || labels[action.kind], params);
}

export function chatServiceAction(row: ChatSummary) {
  return validServiceAction(row.lastMessageServiceAction, true) ? row.lastMessageServiceAction
    : legacyServiceAction(row.lastMessageKind, row.lastMessagePreview);
}
