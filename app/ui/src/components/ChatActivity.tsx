import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import type { CoreClient } from "../core";
import {
  expireChatActivity, noChatActivity, projectChatActivity, type ChatActivity, type ChatActivityAction,
} from "../core/chatActivity";
import { useLocale, type MessageKey } from "../i18n";
import "./chat-activity.css";

const ActivityContext = createContext(noChatActivity);

export function ChatActivityProvider({ client, accountId, source, children }: {
  client: CoreClient; accountId: string | null; source: string | undefined; children: ReactNode;
}) {
  const scope = useMemo(() => ({ client, accountId, source }), [client, accountId, source]);
  const [snapshot, setSnapshot] = useState<{ scope: typeof scope; entries: readonly ChatActivity[] }>();
  useEffect(() => {
    setSnapshot(current => current?.scope === scope ? current : undefined);
    const { client, accountId } = scope;
    if (accountId === null) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let live = noChatActivity;
    function publish(next: readonly ChatActivity[]) {
      if (live === next) return;
      live = next;
      setSnapshot({ scope, entries: next });
      clearTimeout(timer);
      if (next.length) {
        const firstExpiry = Math.min(...next.map(row => row.deadline));
        timer = setTimeout(expire, Math.max(0, Math.ceil(firstExpiry - performance.now())));
      }
    }
    function expire() {
      if (!active) return;
      // A timer can wake fractionally early on a throttled clock.
      const now = performance.now();
      const next = expireChatActivity(live, now);
      if (next === live) timer = setTimeout(expire, 1);
      else publish(next);
    }
    void client.subscribe(change => {
      if (active) publish(projectChatActivity(live, accountId, change, Date.now(), performance.now()));
    }).then(stop => { if (active) unsubscribe = stop; else stop(); })
      .catch(() => { if (active) publish(noChatActivity); });
    return () => { active = false; clearTimeout(timer); unsubscribe?.(); };
  }, [scope]);
  return <ActivityContext.Provider value={snapshot?.scope === scope ? snapshot.entries : noChatActivity}>
    {children}
  </ActivityContext.Provider>;
}

export function useChatActivities() {
  return useContext(ActivityContext);
}

const labels: Record<ChatActivityAction, MessageKey> = {
  typing: "Typing…",
  recording_voice: "Recording a voice message…",
  recording_video: "Recording a video message…",
  uploading: "Uploading…",
  choosing_sticker: "Choosing a sticker…",
  playing: "Playing a game…",
  speaking: "Speaking…",
};

export function ChatActivityLabel({ action }: { action: ChatActivityAction }) {
  const { t } = useLocale();
  return <span className="chat-activity-label">{t(labels[action])}</span>;
}
