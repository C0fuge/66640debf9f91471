import assert from "node:assert/strict";
import { join } from "node:path";

function contrast(left, right) {
  const luminance = value => value.match(/[\d.]+/g).slice(0, 3).map(Number).map(number => {
    const channel = number / 255; return channel <= .04045 ? channel / 12.92 : ((channel + .055) / 1.055) ** 2.4;
  }).reduce((sum, value, index) => sum + value * [.2126, .7152, .0722][index], 0);
  const a = luminance(left), b = luminance(right); return (Math.max(a, b) + .05) / (Math.min(a, b) + .05);
}

export async function checkCachedSearch({ page, screenshotDir, chooseTopic, showFiles }) {
  const button = name => page.getByRole("button", { name, exact: true });
  const panel = () => page.locator('.cached-search-panel');
  const query = () => panel().getByRole("textbox", { name: "Search query", exact: true });
  const submit = () => panel().getByRole("button", { name: "Search saved messages", exact: true });
  const results = () => panel().locator('[data-result-id]');
  const searches = () => page.evaluate(() => window.actionFixture.cachedSearchCalls());
  const opens = () => page.evaluate(() => window.actionFixture.cachedOpenCalls());
  const histories = () => page.evaluate(() => window.actionFixture.cachedHistoryCalls());
  const ready = () => page.waitForFunction(() => {
    const button = document.querySelector('.cached-search-form button'); return button && !button.disabled;
  });
  async function search(value = "saved") { await query().fill(value); await ready(); await submit().click(); await ready(); }
  async function openPanel() { await page.locator('.thread-header').getByRole("button", { name: "Search saved messages", exact: true }).click(); await ready(); }
  async function closePanel() { await panel().getByRole("button", { name: "Close search", exact: true }).click(); await panel().waitFor({ state: "hidden" }); }
  const initialSends = (await page.evaluate(() => window.actionFixture.sends())).length;
  const initialMutations = (await page.evaluate(() => window.actionFixture.calls())).length;
  await page.evaluate(() => window.actionFixture.enableCachedSearch());
  await chooseTopic("Alpha Remote <topic>");
  await page.waitForFunction(() => !document.querySelector('.composer-form textarea').disabled);
  await showFiles();
  const composer = page.locator('.composer-form textarea');
  const draft = await composer.inputValue(), caption = await page.getByRole("textbox", { name: "File caption", exact: true }).inputValue();
  await openPanel();
  const beforeEmpty = (await searches()).length;
  await query().fill("  "); await submit().click(); assert.equal((await searches()).length, beforeEmpty, "empty queries issue no read");
  await search("saved before:bad");
  await panel().getByText("Ignored filters:", { exact: false }).waitFor();
  assert.equal(await panel().locator('mark').first().textContent(), "😀");
  assert.equal(await panel().locator('script').count(), 0);
  assert.match(await results().first().textContent(), /<script>/);
  const firstSearch = (await searches()).at(-1).params;
  assert.equal(firstSearch.context, null); assert.equal(firstSearch.offset, 0); assert.equal(firstSearch.limit, 32);
  assert.equal(firstSearch.thread.topicId, "forum-remote");
  await button("Load more saved messages").click(); await ready();
  const continuation = (await searches()).at(-1).params;
  assert.equal(typeof continuation.context, "string"); assert.equal(continuation.offset, 32);
  const selectedId = await results().last().getAttribute('data-result-id');
  const historyCount = (await histories()).length;
  await results().last().click(); await ready();
  await page.locator('.thread-search-target').waitFor();
  await page.waitForFunction(id => document.activeElement?.getAttribute('data-message-id') === id, selectedId);
  assert.equal(await page.locator('.thread-search-target').getAttribute('data-message-id'), selectedId);
  assert.match(await page.locator('.thread-search-target').textContent(), /Alpha real cached body/);
  assert.equal((await opens()).at(-1).params.context, continuation.context);
  assert.equal((await opens()).at(-1).params.thread.topicId, "forum-remote");
  assert.equal(await composer.inputValue(), draft); assert.equal(await page.getByRole("textbox", { name: "File caption", exact: true }).inputValue(), caption);
  // Scrolling a focused cache page must not invoke the native-capable Older path.
  await page.locator('.thread-scroll').evaluate(element => { element.scrollTop = element.scrollHeight; element.dispatchEvent(new Event('scroll')); element.scrollTop = 0; element.dispatchEvent(new Event('scroll')); });
  assert.equal((await histories()).length, historyCount);
  if (screenshotDir) await page.screenshot({ path: join(screenshotDir, "cached-search-focused-desktop.png"), fullPage: true });
  // A held second open is older navigation intent than Back to latest, even
  // though its actual backend request must remain admitted until settlement.
  await page.evaluate(() => window.actionFixture.nextCachedOpen("hold"));
  const beforeBackOpen = (await opens()).length; await results().first().click();
  await page.waitForFunction(count => window.actionFixture.cachedOpenCalls().length === count + 1, beforeBackOpen);
  await button("Back to latest saved messages").click();
  await page.locator('.thread-search-target').waitFor({ state: "hidden" });
  assert.equal((await histories()).at(-1).params.window.kind, "latest");
  assert.equal(await submit().isDisabled(), true, "Back does not invent completion of a held open");
  await page.evaluate(() => window.actionFixture.releaseCachedOpen()); await ready();
  assert.equal(await page.locator('.thread-search-target').count(), 0, "late second open cannot overwrite Back to latest");
  assert.equal(await button("Back to latest saved messages").count(), 0);
  assert.equal(await results().count(), 64, "Back retains result session");
  await results().last().click(); await ready(); await page.locator('.thread-search-target').waitFor();
  await page.evaluate(() => window.actionFixture.nextCachedOpen("hold"));
  const beforeRefreshOpen = (await opens()).length; await results().first().click();
  await page.waitForFunction(count => window.actionFixture.cachedOpenCalls().length === count + 1, beforeRefreshOpen);
  await page.locator('.thread-header').getByRole("button", { name: "Refresh", exact: true }).click();
  await page.locator('.thread-search-target').waitFor({ state: "hidden" });
  assert.equal((await histories()).at(-1).params.window.kind, "refresh");
  assert.equal(await submit().isDisabled(), true, "Refresh leaves actual open admission occupied");
  await page.evaluate(() => window.actionFixture.releaseCachedOpen()); await ready();
  assert.equal(await page.locator('.thread-search-target').count(), 0, "late open cannot overwrite explicit Refresh");
  // Invalid or missing native shapes are failures, never phantom empty success.
  for (const mode of ["foreign", "malformed", "missingContext", "error"]) {
    await page.evaluate(mode => window.actionFixture.nextCachedSearch(mode), mode); await search();
    await panel().getByText("Search again before opening or loading more results.", { exact: false }).waitFor();
    assert.equal(await results().count(), 0);
  }
  await search("missing"); await panel().getByText("No matching saved messages.", { exact: true }).waitFor();
  await search();
  for (const mode of ["missing", "malformed", "error"]) {
    await page.evaluate(mode => window.actionFixture.nextCachedOpen(mode), mode);
    const before = (await opens()).length; await results().first().click(); await ready();
    assert.equal((await opens()).length, before + 1); assert.equal(await page.locator('.thread-search-target').count(), 0);
    assert.equal((await opens()).at(-1).params.context === null, false, "no fallback without search owner context");
    await search();
  }
  // A changed input invalidates a held reply but does not release actual admission.
  await page.evaluate(() => window.actionFixture.nextCachedSearch("hold")); await submit().click();
  await query().fill("new query"); assert.equal(await submit().isDisabled(), true);
  const heldCount = (await searches()).length; await page.evaluate(() => window.actionFixture.releaseCachedSearch()); await ready();
  assert.equal(await results().count(), 0); assert.equal((await searches()).length, heldCount);
  await search();
  await page.evaluate(() => window.actionFixture.nextCachedSearch("hold")); await submit().click();
  await closePanel(); await page.locator('.thread-header').getByRole("button", { name: "Search saved messages", exact: true }).click();
  assert.equal(await submit().isDisabled(), true, "reopen cannot overlap a held actual request");
  await page.evaluate(() => window.actionFixture.releaseCachedSearch()); await ready(); assert.equal(await results().count(), 0);
  // Delayed subscription must settle before reads; rejection cannot expose Refresh.
  await closePanel(); await page.evaluate(() => window.actionFixture.subscriptionMode("hold"));
  await page.locator('.thread-header').getByRole("button", { name: "Search saved messages", exact: true }).click();
  await query().fill("saved"); const beforeWatch = (await searches()).length;
  assert.equal(await submit().isDisabled(), true); await page.evaluate(() => window.actionFixture.releaseSubscriptions()); await ready();
  assert.equal((await searches()).length, beforeWatch);
  await closePanel(); await page.evaluate(() => window.actionFixture.subscriptionMode("error"));
  await page.locator('.thread-header').getByRole("button", { name: "Search saved messages", exact: true }).click();
  await panel().getByText("Could not watch account changes. Close and reopen search.", { exact: true }).waitFor();
  assert.equal(await submit().isDisabled(), true); await closePanel(); await page.evaluate(() => window.actionFixture.subscriptionMode("normal")); await openPanel();
  await search();
  // Locale/theme updates relabel an existing session; they do not restart reads.
  const localeSearches = (await searches()).length;
  await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru", theme: "light", accent: "#ffffff" }));
  await panel().getByRole("heading", { name: "Поиск в сохранённых сообщениях", exact: true }).waitFor();
  assert.equal((await searches()).length, localeSearches); assert.match(await results().first().textContent(), /Saved hit/);
  await page.setViewportSize({ width: 390, height: 844 });
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), true);
  assert.equal(await panel().evaluate(element => element.scrollWidth <= element.clientWidth + 1), true);
  await results().first().focus(); await page.keyboard.press("Enter");
  await page.locator('.thread-search-target').waitFor();
  for (const [theme, accent] of [["light", "#ffffff"], ["dark", "#000000"]]) {
    await page.evaluate(change => window.actionFixture.externalPreferences(change), { theme, accent });
    await page.waitForFunction(({ theme, accent }) => document.documentElement.dataset.theme === theme
      && getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() === accent, { theme, accent });
    const actual = await page.locator('.thread-search-target').evaluate(element => {
      let parent = element.parentElement, fill = "rgba(0, 0, 0, 0)";
      while (parent) { fill = getComputedStyle(parent).backgroundColor; if (fill !== "rgba(0, 0, 0, 0)" && fill !== "transparent") break; parent = parent.parentElement; }
      const style = getComputedStyle(element); return { fill, outline: style.outlineColor, width: Number.parseFloat(style.outlineWidth) };
    });
    assert.ok(actual.width >= 2 && contrast(actual.fill, actual.outline) >= 4.5, `${theme}/${accent}: actual target outline contrasts with its canvas`);
  }
  assert.equal(await composer.inputValue(), draft); assert.equal(await page.getByRole("textbox", { name: "Подпись к файлу", exact: true }).inputValue(), caption);
  if (screenshotDir) await page.screenshot({ path: join(screenshotDir, "cached-search-russian-mobile.png"), fullPage: true });
  await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "en", theme: "dark" }));
  await button("Back to latest saved messages").click(); await closePanel(); await page.setViewportSize({ width: 1280, height: 900 });
  // Whole-chat context retains its parent scope when a result belongs to a topic.
  await button("Whole chat").click(); await openPanel(); await search();
  for (let index = 0; index < 7; ++index) { await button("Load more saved messages").click(); await ready(); }
  assert.equal(await results().count(), 256); assert.equal(await button("Load more saved messages").count(), 0);
  await panel().getByText("Review limit reached. More saved messages may match; narrow the query or search again.", { exact: true }).waitFor();
  await results().filter({ hasText: "cached-398 " }).click(); await ready(); await page.locator('.thread-search-target').waitFor();
  assert.equal((await opens()).at(-1).params.thread.topicId, null);
  await button("Back to latest saved messages").click(); await search();
  const beforeRevoke = (await opens()).length;
  await page.evaluate(() => window.actionFixture.nextCachedOpen("hold")); await results().first().click();
  await page.evaluate(() => window.actionFixture.revokeSearch("Alpha"));
  await page.evaluate(() => window.actionFixture.releaseCachedOpen()); await ready();
  assert.equal(await page.locator('.thread-search-target').count(), 0); assert.equal((await opens()).length, beforeRevoke + 1);
  assert.equal(await results().count(), 0, "original owner invalidation drops issued search results"); await search();
  // Old account reply/open cannot replace the other account's actual history.
  await page.evaluate(() => window.actionFixture.nextCachedOpen("hold")); await results().first().click();
  await button("Beta, Fixture, connected").click(); await page.getByRole("button").filter({ hasText: "Beta chat" }).click();
  await page.evaluate(() => window.actionFixture.releaseCachedOpen()); await page.getByRole("heading", { name: "Beta chat", exact: true }).waitFor();
  assert.equal(await page.locator('.thread-search-target').count(), 0); assert.equal(await panel().count(), 0);
  await openPanel(); await search(); await page.evaluate(() => window.actionFixture.nextCachedSearch("hold")); await submit().click();
  await button("Alpha, Fixture, connected").click(); await page.getByRole("button").filter({ hasText: "Alpha chat" }).click();
  await page.evaluate(() => window.actionFixture.releaseCachedSearch()); assert.equal(await panel().count(), 0);
  await chooseTopic("Alpha Remote <topic>"); await showFiles();
  assert.equal(await composer.inputValue(), draft); assert.equal(await page.getByRole("textbox", { name: "File caption", exact: true }).inputValue(), caption);
  assert.equal((await page.evaluate(() => window.actionFixture.sends())).length, initialSends);
  assert.equal((await page.evaluate(() => window.actionFixture.calls())).length, initialMutations);
  const historyCalls = await histories();
  assert.equal(historyCalls.filter(call => call.params.window.kind === "refresh").length, 1, "only the explicit Refresh regression uses native-capable history");
  assert.ok(historyCalls.every(call => ["latest", "refresh"].includes(call.params.window.kind)), "search/focus/scroll/back never issues automatic older or gap-fill requests");
}
