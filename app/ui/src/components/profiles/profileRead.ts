import { photoContext,photoUserId } from "../../core/profilePhotos";
import type { CoreClient, MentionSelection, Message, ProfileView, ReplyOwnerContext, ReplySelection, ThreadKey } from "../../core";
import { failureText } from "../thread/shared";
import { userProof,userWork } from "./userControls";

export type ProfileTarget = { kind: "own"; accountId: string }
  | { kind: "sender"; thread: ThreadKey; selection: ReplySelection }
  | { kind: "mention"; thread: ThreadKey; selection: ReplySelection; mention: MentionSelection };
export const profileAccount = (target: ProfileTarget) => target.kind === "own" ? target.accountId : target.thread.accountId;
const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);
const nullableText = (value: unknown) => value === null || typeof value === "string";
const nullableBoolean = (value: unknown) => value === null || typeof value === "boolean";
function decimal(value: unknown, signed: boolean): value is string {
  if (typeof value !== "string" || !(signed ? /^(0|-[1-9]\d{0,18}|[1-9]\d{0,18})$/ : /^(0|[1-9]\d{0,19})$/).test(value)) return false;
  const number = BigInt(value);
  return signed ? number >= -9223372036854775808n && number <= 9223372036854775807n : number <= 18446744073709551615n;
}
export function validProfile(value: unknown, accountId: string): value is ProfileView {
  if (!object(value) || value.accountId !== accountId || !object(value.profile)
    || !(value.photoContext===null||photoContext(value.photoContext))
    || !(value.userContext===undefined||value.userContext===null||userProof(value.userContext))
    || !(value.contactContext===undefined||value.contactContext===null||userProof(value.contactContext))) return false;
  const p = value.profile;
  return (value.photoContext===null||photoUserId(p.userId))&&typeof p.userId === "string" && p.userId.length > 0 && new TextEncoder().encode(p.userId).length <= 256
    && typeof p.displayName === "string"
    && [p.firstName, p.lastName, p.username, p.phone, p.bio, p.birthday].every(nullableText)
    && [p.isBlocked, p.isContact, p.isPremium].every(nullableBoolean)
    && (p.commonChatsCount === null || decimal(p.commonChatsCount, false))
    && (p.status === null || object(p.status) && typeof p.status.state === "string"
      && (p.status.lastSeenAt === null || decimal(p.status.lastSeenAt, true))
      && (p.status.until === null || decimal(p.status.until, true)));
}

// A whole-chat read can select a stored topic message. The core resolves its sender.
export function senderSelection(thread: ThreadKey, message: Message, context: ReplyOwnerContext | null): ReplySelection | null {
  if (!context || context.accountId !== thread.accountId || !/^[a-f0-9]{32}$/.test(context.sessionId)
    || !/^[a-f0-9]{32}$/.test(context.contextToken) || thread.topicId !== null && thread.topicId !== message.topicId
    || message.deleted || !message.messageId || message.messageId.startsWith("local:")
    || new TextEncoder().encode(message.messageId).length > 256 || !decimal(message.rowKey, true) || BigInt(message.rowKey) <= 0n
    || ["sending", "failed"].includes(message.delivery ?? "")) return null;
  return { messageId: message.messageId, rowKey: message.rowKey, ownerContext: context };
}

export function profileRead(client: CoreClient, target: ProfileTarget) {
  let invalidationSerial=0;const invalidatedUsers=new Map<string,number>();
  let epoch = 0, origin=0,busy = false, value: ProfileView | null = null, notice = "",proofStale=false;
  return {
    snapshot: () => ({ busy, value, notice,proofStale }),
    origin(){const current=origin;return()=>current===origin;},
    current(){const current=epoch;return()=>current===epoch&&!proofStale&&value!==null&&!busy;},
    profileInvalidated(userId:string){invalidatedUsers.set(userId,++invalidationSerial);if(value?.profile.userId!==userId)return false;++epoch;proofStale=true;notice="Previous profile observations. Refresh explicitly for current fields.";return true;},
    previous(){++epoch;proofStale=true;notice="Previous blocking observations. Refresh before another action.";},
    invalidate() { ++origin;++epoch; value = null;proofStale=true;notice = "The account or message changed. Refresh the profile."; },
    async read() {
      if (busy) return;
      const original = ++epoch,readInvalidation=invalidationSerial;++origin;
      busy = true; value = null; notice = "";
      try {
        const result = target.kind === "own" ? await client.getOwnProfile({ accountId: target.accountId })
          : target.kind === "sender" ? await client.getSenderProfile({ thread: target.thread, selection: target.selection })
          : await client.getMentionProfile?.({ thread: target.thread, selection: target.selection, mention: target.mention });
        if (original !== epoch) return;
        if (!validProfile(result, profileAccount(target))) throw { code: "internal" };
        if (target.kind === "mention" && (result.profile.userId !== target.mention.userId
          || result.photoContext !== null || result.userContext || result.contactContext)) throw { code: "internal" };
        if((invalidatedUsers.get(result.profile.userId)??0)>readInvalidation)throw {code:"conflict"};
        value = result;proofStale=false;
      } catch (cause) { if (original === epoch) notice = failureText(cause); }
      finally { busy = false; }
    },
  };
}

// Reads become eligible only after the watch is active. A failed/delayed watch
// must never leave Refresh able to issue an unobserved request.
export function watchProfile(client: CoreClient, target: ProfileTarget, session: ReturnType<typeof profileRead>,
  changed: () => void, available: () => boolean,invalidated:()=>void=()=>{}) {
  let disposed = false, watching = false, failed = false;
  const ledger=userWork(client),unwatch=ledger.subscribe((accountId,write,source,userId)=>{if(!disposed&&write&&accountId===profileAccount(target)){if(source==="ownProfile"&&userId){if(session.profileInvalidated(userId))invalidated();}else{invalidated();session.previous();}changed();}});
  let unsubscribe: (() => void) | undefined;
  async function read() {
    if (disposed || !watching || !available()||ledger.writing(profileAccount(target))) return;
    invalidated();const pending = session.read(); changed(); await pending;
    changed();
  }
  void (async () => {
    try {
      const stop = await client.subscribe(change => {
        if(!disposed&&change.kind==="profileInvalidated"&&change.accountId===profileAccount(target)){if(session.profileInvalidated(change.userId)){invalidated();changed();}return;}
        if (!disposed && (change.kind === "reset" || change.kind === "inventory" || change.kind === "storageUnavailable"
          || change.kind === "account" && change.accountId === profileAccount(target)
          || target.kind!=="own"&&(change.kind==="historyClear"||change.kind==="topics")&&change.accountId===target.thread.accountId&&change.chatId===target.thread.chatId)) {
          invalidated();session.invalidate(); changed();
        }
      });
      if (disposed) { stop(); return; }
      unsubscribe = stop; watching = true; changed();
      await read();
    } catch {
      if (disposed) return;
      watching = false; failed = true; invalidated();session.invalidate(); changed();
    }
  })();
  return {
    snapshot: () => ({ watching, failed }), read,
    origin(){const current=session.origin();return()=>!disposed&&watching&&available()&&current();},
    current(){const current=session.current();return()=>!disposed&&watching&&available()&&current();},
    dispose() { disposed = true; watching = false; invalidated();session.invalidate(); unsubscribe?.();unwatch(); },
  };
}
