import assert from "node:assert/strict";
import test from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { LocalActivitySection, LocalContactProfile } from "../src/components/profiles/LocalActivity";
import { nativeLastSeenIsVague, validLocalActivity, type LocalActivityView } from "../src/core/localActivity";

const thread = { accountId: "owner", chatId: "dm", topicId: null };
const today = Date.now() - 10_000;
const time = (gap: number) => String(today - gap);
const view: LocalActivityView = { thread, userId: "peer", incarnation: "10", status: null, entries: [
  { at: time(0), kind: "message" }, { at: time(1000), kind: "typing" },
] };
const clear = async () => null;

test("local activity response is bounded, newest first and bound to the exact DM", () => {
  assert.equal(validLocalActivity(view, thread), true);
  assert.equal(validLocalActivity(view, { ...thread, accountId: "another" }), false);
  assert.equal(validLocalActivity(view, { ...thread, topicId: "topic" }), false);
  assert.equal(validLocalActivity({ ...view, entries: [...view.entries].reverse() }, thread), false);
  assert.equal(validLocalActivity({ ...view, entries: Array(11).fill(view.entries[0]) }, thread), false);
  assert.equal(validLocalActivity({ ...view, entries: [{ at: time(0), kind: "aggregate" }] }, thread), false);
});

test("the DM profile shows exact native status first and renders a tracked fallback for vague status", () => {
  function render(status: LocalActivityView["status"]) {
    return renderToStaticMarkup(createElement(LocalContactProfile, {
      model: { view: { ...view, status }, clear }, title: "Synthetic peer", accountLabel: "Archive", close() {},
    }));
  }
  const vague = { state: "recently", lastSeenAt: null, until: null };
  assert.equal(nativeLastSeenIsVague(vague, Date.now()), true);
  const tracked = render(vague);
  assert.match(tracked, /\(tracked\)/);
  assert.match(tracked, /Sent a message.*Was typing/);
  assert.match(tracked, /Clear activity/);
  const precise = render({ ...vague, state: "offline", lastSeenAt: time(2000) });
  assert.match(precise, /Last seen/);
  assert.doesNotMatch(precise, /\(tracked\)/);
  assert.match(render({ ...vague, state: "online", until: String(Date.now() + 2000) }), /Online/);
  assert.match(render({ ...vague, state: "online", until: time(0) }), /\(tracked\)/);
});

test("hidden activity renders no list or clear button", () => {
  assert.equal(renderToStaticMarkup(createElement(LocalActivitySection, { model: { view: null, clear } })), "");
  const empty = renderToStaticMarkup(createElement(LocalActivitySection, { model: { view: { ...view, entries: [] }, clear } }));
  assert.match(empty, /disabled=.*Clear activity/);
  assert.match(empty, /Nothing seen yet/);
});
