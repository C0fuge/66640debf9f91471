import assert from "node:assert/strict";
import test from "node:test";
import { searchSettings } from "../src/preferences/settingsSearch";

const targets = (query: string, locale: "en" | "ru" = "en") => searchSettings(query, locale, []).map(row => row.target);

test("settings search ranks field labels first and covers localized sections, labels and keywords", () => {
  assert.deepEqual(targets("  QUIET    HOURS  "), ["quiet-hours", "quiet-start", "quiet-end"]);
  assert.deepEqual(targets("quiet hours start"), ["quiet-start"]);
  assert.deepEqual(targets("do not disturb"), ["quiet-hours"]);
  assert.deepEqual(targets("DAY BLUE"), ["theme"]);
  assert.deepEqual(targets("keyboard shortcut"), ["send-keys", "escape-to-tray"]);
  assert.deepEqual(targets("start hidden"), ["start-hidden"]);
  assert.deepEqual(targets("счётчик непрочитанных", "ru"), ["tray-badge", "badge-count-muted"]);
  assert.deepEqual(targets("automatic opening"), ["mark-read-on-open"]);
  assert.deepEqual(targets("автоматически при открытии", "ru"), ["mark-read-on-open"]);
  assert.deepEqual(targets("data and storage"), ["auto-download"]);
  assert.deepEqual(targets("автозагрузка голосовые", "ru"), ["auto-download"]);
  assert.deepEqual(targets("font"), ["messageTextSize"]);
  assert.deepEqual(targets("Тихие часы", "ru"), ["quiet-hours", "quiet-start", "quiet-end"]);
  assert.deepEqual(targets("НЕ БЕСПОКОИТЬ", "ru"), ["quiet-hours"]);
  assert.deepEqual(targets("тёмная", "ru"), ["theme"]);
  assert.deepEqual(targets("категории отношений", "ru"), ["relationships"]);
});

test("blank queries, account data and unavailable controls produce no false matches", () => {
  for (const value of ["", "  ", "Alpha internal profile", "#112233", "<script>"]) assert.deepEqual(targets(value), []);
  assert.deepEqual(searchSettings("read receipts", "en", ["ghost"]).map(row => row.target), ["mark-read-on-open"]);
  assert.deepEqual(searchSettings("read receipts", "en", ["ghost", "mark-read-on-open"]), []);
  assert.deepEqual(searchSettings("категории отношений", "ru", ["relationships"]), []);
  assert.deepEqual(searchSettings("язык", "ru", ["language"]), []);
  assert.deepEqual(searchSettings("ghost mode", "ru", []), []);
  assert.deepEqual(searchSettings("start hidden", "en", ["start-hidden"]), []);
});
