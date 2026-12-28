import assert from "node:assert/strict";
import test from "node:test";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { formatCommentCount, LocaleProvider, renderAppNotice, translate, type Locale } from "../src/i18n";
import { featureMessages } from "../src/i18n/features";
import { shellMessages } from "../src/i18n/shell";
import type { Attachment, CoreClient, MediaJob, Message, OutboxItem, PollSnapshot, ThreadKey } from "../src/core";
import { AttachmentSummary, attachmentBytes, attachmentFacts } from "../src/components/thread/AttachmentSummary";
import { PollSummary } from "../src/components/thread/PollCard";
import { RichText } from "../src/components/thread/RichText";
import { pinnedPages } from "../src/components/thread/pinnedPages";
import { memberPages } from "../src/components/thread/members";
import { sharedMedia } from "../src/components/thread/sharedMedia";
import { topicPages } from "../src/components/thread/topics";
import { mediaJobError } from "../src/components/thread/mediaJobs";
import { messageDate } from "../src/components/thread/history";
import { uploadNotice } from "../src/components/composer/fileIngress";
import { replySelection } from "../src/components/composer/drafts";
import { fieldsFor, settingsPayload, SettingsIssue, settingsIssueText } from "../src/components/accounts/settings";

const thread: ThreadKey = { accountId: "synthetic-account", chatId: "synthetic-chat", topicId: null };
const attachment: Attachment = { kind: "document", name: "Photo", mime: "text/plain", bytes: "18446744073709551615",
  width: null, height: null, durationSeconds: null, hasSpoiler: false };
const message: Message = { rowKey: "1", messageId: "synthetic-message", topicId: null, direction: "in", senderName: "Online",
  sentAt: "0", text: "Close poll", entities: [], mediaKind: "document", attachment,
  edited: false, deleted: false, delivery: null, replyTo: null };
function render(locale: Locale, children: ReactNode) {
  return renderToStaticMarkup(createElement(LocaleProvider, { locale, children }));
}

test("feature catalogs retain interpolation slots, and translated controls leave literal content untouched", () => {
  for (const [key, value] of Object.entries(featureMessages)) {
    assert.equal(value.en, key);
    assert.ok(value.ru.length > 0, key);
    const slots = (text: string) => [...text.matchAll(/\{([A-Za-z][A-Za-z0-9]*)\}/g)].map(match => match[1]).sort();
    assert.deepEqual(slots(value.ru), slots(key), key);
  }
  const poll: PollSnapshot = { id: "synthetic-poll", question: "Close poll", options: [
    { id: "opaque-option", text: "Photo <literal>", votes: "18446744073709551615", chosen: true, correct: null },
  ], totalVoters: "18446744073709551615", closed: false, multiple: false, quiz: false, anonymous: true,
    closeAt: null, solution: null, solutionEntities: [] };
  const html = render("ru", createElement(PollSummary, { thread, message: { ...message, poll }, disabled: false,
    select: () => assert.fail("rendering must never vote") }));
  assert.match(html, /Открыть опрос/);
  assert.match(html, /<strong dir="auto">Close poll<\/strong>/);
  assert.match(html, /Photo &lt;literal&gt;/);
  assert.match(html, /18[\s\u00a0]446[\s\u00a0]744[\s\u00a0]073[\s\u00a0]709[\s\u00a0]551[\s\u00a0]615/);
  assert.doesNotMatch(html, /551[\s\u00a0]616|<literal>/);
  assert.equal(translate("ru", "Chat preferences for {title}", { title: "Close poll {field}" }),
    "Настройки чата «Close poll {field}»");
});

test("comment counts use the number and plural forms of the active locale", () => {
  assert.equal(formatCommentCount("en", 1), "1 comment");
  assert.equal(formatCommentCount("en", 1234), "1,234 comments");
  for (const [count, noun] of [[1, "комментарий"], [2, "комментария"], [5, "комментариев"],
    [11, "комментариев"], [21, "комментарий"], [22, "комментария"]] as const) {
    assert.equal(formatCommentCount("ru", count), `${count} ${noun}`);
  }
});

test("attachment and rich-text disclosure labels translate without revealing or translating private content", () => {
  const shown = render("ru", createElement(AttachmentSummary, { thread, message }));
  assert.match(shown, /<strong class="attachment-kind-label">Документ<\/strong>/);
  assert.match(shown, />Photo<\/span>/, "a filename matching a catalog key remains literal");
  const hidden = render("ru", createElement(AttachmentSummary, { thread,
    message: { ...message, attachment: { ...attachment, name: "private synthetic filename", hasSpoiler: true } } }));
  assert.match(hidden, /Показать сведения о вложении/);
  assert.doesNotMatch(hidden, /private synthetic|text\/plain|18[\s\u00a0]446/);
  const text = "Photo <literal>";
  const rich = render("ru", createElement(RichText, { text, entities: [{ type: "spoiler", offset: 0, length: text.length }] }));
  assert.match(rich, /aria-label="Показать спойлер"/);
  assert.match(rich, /aria-hidden="true">Photo &lt;literal&gt;/);
  assert.doesNotMatch(rich, /<literal>/);
  const quote = render("ru", createElement(RichText, { text, entities: [{ type: "blockquote", offset: 0, length: text.length, collapsed: true }] }));
  assert.match(quote, /aria-label="Цитата"/);
  assert.match(quote, /Photo &lt;literal&gt;/);
});

test("actual stored page failures change display language without replacing traversal state or issuing reads", async () => {
  for (const code of ["invalid_request", "not_found", "unsupported", "conflict", "unavailable", "internal"]) {
    let calls = 0;
    const fail = async () => { ++calls; throw { code, detail: "private synthetic native payload" }; };
    const client = { listPinnedMessages: fail, listChatMembers: fail, searchMedia: fail, listChatTopics: fail } as unknown as CoreClient;
    const sessions = [pinnedPages(client, thread), memberPages(client, thread), sharedMedia(client, thread, "photo"), topicPages(client, thread)];
    for (const session of sessions) {
      await session.read(true);
      const original = session.snapshot();
      assert.equal(original.stale, true);
      assert.match(original.notice, /\./);
      const english = renderAppNotice("en", original.notice), russian = renderAppNotice("ru", original.notice);
      assert.equal(english, original.notice);
      assert.notEqual(russian, english);
      assert.doesNotMatch(russian, /Refresh|Reload|private synthetic/);
      assert.deepEqual(session.snapshot(), original);
      assert.equal(renderAppNotice("en", original.notice), english);
    }
    assert.equal(calls, 4);
  }
  assert.equal(renderAppNotice("ru", "unrecognized native text <literal>"), "unrecognized native text <literal>");
});

test("uncertain media failure reasons all retain translated recovery guidance", () => {
  const reasons = ["notCached", "unsafeCache", "changed", "tooLarge", "destinationExists", "unsupportedDestination", "unavailable", "internal"] as const;
  for (const reason of reasons) {
    const job: MediaJob = { id: "synthetic-job", sessionId: "synthetic-session", requestKey: "synthetic-request", thread,
      messageId: message.messageId, kind: "save", state: "unknown", cancelRequested: false, doneBytes: null, totalBytes: null,
      error: { code: "unavailable", reason, outcomeUnknown: true } };
    const stored = mediaJobError(job), translated = renderAppNotice("ru", stored);
    assert.notEqual(translated, stored);
    assert.match(translated, /^Результат неизвестен\. Сохранённая копия/);
    assert.doesNotMatch(translated, /The |This |Choose |Download /);
    assert.equal(renderAppNotice("en", stored), stored);
  }
});

test("locale numbers retain u64 precision, dates retain ISO identity, and reply placeholders retain provenance", () => {
  assert.equal(attachmentBytes("18446744073709551615", "en"), "18,446,744,073,709,551,615 bytes");
  assert.equal(attachmentBytes("18446744073709551615", "ru"),
    new Intl.NumberFormat("ru-RU").format(18446744073709551615n) + " байт");
  assert.deepEqual(attachmentFacts({ ...attachment, bytes: null, mime: null, width: 640, height: 480 }, "ru"), ["640 × 480 пикс."]);
  const item: OutboxItem = { id: "synthetic-send", thread, kind: "sendFile", state: "sending", outcomeUnknown: false,
    doneBytes: "9007199254740993", totalBytes: "18446744073709551615", echoRowKey: null, nextAttemptAt: null };
  assert.equal(uploadNotice(item, "ru"), "Загружено " + new Intl.NumberFormat("ru-RU").format(9007199254740993n)
    + " байт из " + new Intl.NumberFormat("ru-RU").format(18446744073709551615n));
  const en = messageDate("-1", "en")!, ru = messageDate("-1", "ru")!;
  assert.equal(en.iso, ru.iso);
  assert.equal(ru.day, new Intl.DateTimeFormat("ru-RU", { year: "numeric", month: "long", day: "numeric" }).format(new Date(-1)));
  assert.notEqual(en.day, ru.day);
  for (const value of ["9223372036854775807", "-9223372036854775808", "not-a-date"]) assert.equal(messageDate(value, "ru"), null);
  const context = { accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) };
  const empty = replySelection(thread, { ...message, text: null, mediaKind: null, attachment: null }, context)!;
  const literal = replySelection(thread, { ...message, text: "Message" }, context)!;
  const hidden = replySelection(thread, { ...message, text: "classified", mediaKind: null,
    entities: [{ type: "spoiler", offset: 0, length: 10 }] }, context)!;
  assert.equal(hidden.previewLabel, "Message");
  assert.equal(hidden.preview, "Message");
  assert.equal(empty.previewLabel, "Message");
  assert.equal(literal.previewLabel, null, "literal user text equal to the placeholder must not be translated");
  assert.equal(empty.ownerContext, context);
  assert.equal(literal.preview, "Message");
});

test("stored schema validation errors translate only their structured reason, preserving connector field labels", () => {
  const fields = fieldsFor({ required: ["synthetic"], properties: { synthetic: { type: "string", title: "Photo <literal> {field}" } } });
  let stored: SettingsIssue | undefined;
  try { settingsPayload(fields, { values: {}, secretsSet: [] }, new Map()); }
  catch (cause) { assert.ok(cause instanceof SettingsIssue); stored = cause; }
  assert.ok(stored);
  assert.equal(settingsIssueText(stored, "en"), "Photo <literal> {field} is required.");
  assert.equal(settingsIssueText(stored, "ru"), "Заполните поле «Photo <literal> {field}».");
  assert.equal(settingsIssueText(stored, "en"), stored.message);
});

// Namespaces deliberately share common labels; spread order must not choose a
// different translation accidentally when a later feature adds the same key.
test("shared shell and feature labels agree in both locales", () => {
  const features: Record<string, {en:string;ru:string}> = featureMessages;
  for (const [key, value] of Object.entries(shellMessages)) {
    if (Object.hasOwn(features,key)) assert.deepEqual(value,features[key],key);
  }
});
