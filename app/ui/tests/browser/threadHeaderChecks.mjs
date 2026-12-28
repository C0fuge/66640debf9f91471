import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { pressThreadAction, threadActionsButton } from "./threadActions.mjs";

export async function checkThreadHeader({ page, screenshotDir }) {
  const header = page.locator(".thread-header");
  const actions = page.locator(".thread-action-list");
  const more = threadActionsButton(page);
  const firstAction = actions.locator("button:enabled").first();
  const calls = () => page.evaluate(() => window.actionFixture.calls());
  const previousCalls = await calls();
  assert.equal(await header.evaluate(async element => {
    const fonts = await document.fonts.load('600 14px "Open Sans"', "Saved Привет");
    const search = element.querySelector(".thread-search-button").getBoundingClientRect();
    const more = element.querySelector(".thread-header-actions > button").getBoundingClientRect();
    return fonts.length > 0 && element.getBoundingClientRect().height === 54
      && search.width === 40 && more.width === 44 && more.height === 54;
  }), true, "the bundled font and native toolbar dimensions render at the desktop scale");
  assert.equal(await header.getByRole("button", { name: "Refresh", exact: true }).count(), 0);
  await more.focus();
  await page.keyboard.press("Enter");
  await actions.waitFor();
  await page.keyboard.press("Tab");
  assert.equal(await firstAction.evaluate(button => button === document.activeElement), true);
  await page.keyboard.press("Escape");
  await actions.waitFor({ state: "hidden" });
  assert.equal(await more.evaluate(button => button === document.activeElement), true);
  if (screenshotDir) {
    await mkdir(screenshotDir, { recursive: true });
    await page.screenshot({ path: join(screenshotDir, "thread-header-wide.png") });
  }

  await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru" }));
  await page.setViewportSize({ width: 375, height: 667 });
  await header.getByRole("button", { name: "Поиск в сохранённых сообщениях", exact: true }).waitFor();
  await more.click();
  await actions.waitFor();
  assert.equal(await header.evaluate(element => {
    const header = element.getBoundingClientRect();
    const heading = element.querySelector("h2").getBoundingClientRect();
    const controls = element.querySelector(".thread-header-actions").getBoundingClientRect();
    const list = element.querySelector(".thread-action-list").getBoundingClientRect();
    return header.height === 54 && heading.width > 80 && heading.right <= controls.left
      && list.left >= 0 && list.right <= innerWidth && list.bottom <= innerHeight;
  }), true, "the fixed header row leaves room for the title and the menu fits on a narrow screen");
  assert.equal(await actions.evaluate(element => {
    const button = element.querySelector("button:enabled");
    const rect = button.getBoundingClientRect();
    return button.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2));
  }), true, "menu controls render above the timeline and receive pointer events");
  if (screenshotDir) await page.screenshot({ path: join(screenshotDir, "thread-header-actions-russian-375.png") });
  await page.locator(".thread-heading h2").click();
  await actions.waitFor({ state: "hidden" });
  assert.deepEqual(await calls(), previousCalls, "disclosing, tabbing and dismissing make no action calls");
  await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "en" }));
  await page.setViewportSize({ width: 1280, height: 900 });
  await header.getByRole("button", { name: "Search saved messages", exact: true }).waitFor();
  await pressThreadAction(page, "Attachment jobs");
  const jobs = page.locator(".media-jobs-panel");
  await jobs.getByRole("button", { name: "Close panel", exact: true }).click();
  await jobs.waitFor({ state: "hidden" });
  assert.equal(await more.evaluate(button => button === document.activeElement), true, "closing a dialog restores the header disclosure focus");
}
