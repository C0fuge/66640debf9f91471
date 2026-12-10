import { strict as assert } from "node:assert";
import { test } from "node:test";
import type { HistoryItem } from "../src/core";
import { groupHistoryRows } from "../src/components/thread/history";

function member(messageId: string, groupedId?: string, topicId: string | null = null) {
  const item: HistoryItem = { kind: "message", message: {
    rowKey: messageId, messageId, groupedId, topicId, direction: "out", sentAt: "1700000000000",
    senderName: "Sender", text: null, replyTo: null, entities: [], mediaKind: "photo",
    edited: false, deleted: false, delivery: null,
  } };
  return { key: messageId, item, day: null };
}

test("Telegram albums group only adjacent observed members and retain original rows", () => {
  const first = member("1", "-23"), second = member("2", "-23");
  const gap = { key: "missing", item: { kind: "gap", gapId: "missing" } as const, day: null };
  const third = member("3", "-23");
  const topic = member("4", "-23", "77");
  const different = member("5", "-23", "88");
  const max = member("6");
  const isolated = member("7", "-23");
  const grouped = groupHistoryRows([first, second, gap, third, topic, different, max, isolated]);
  assert.deepEqual(grouped.map(rows => rows.map(row => row.key)), [["1", "2"], ["missing"], ["3"], ["4"], ["5"], ["6"], ["7"]]);
  assert.equal(grouped[0][0], first);
  assert.equal(grouped[0][1], second);
});
