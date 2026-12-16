import assert from "node:assert/strict";
import { join } from "node:path";
import { checkNamedPalettes } from "./namedPaletteChecks.mjs";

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
  async function checkContainedLayout(label) {
    const geometry = await panel().evaluate(element => {
      const panel = element.getBoundingClientRect(), pane = element.closest('.thread-pane').getBoundingClientRect();
      const composer = element.closest('.thread-column').querySelector('.thread-composer').getBoundingClientRect();
      const body = element.querySelector('.cached-search-body'), pager = element.querySelector('.cached-search-footer button');
      const bodyStyle = getComputedStyle(body);
      const paging = pager.getBoundingClientRect(), hit = document.elementFromPoint(paging.x + paging.width / 2, paging.y + paging.height / 2);
      return { panelBottom: panel.bottom, paneBottom: pane.bottom, composerTop: composer.top, pagingBottom: paging.bottom,
        hit: hit === pager || pager.contains(hit), bodyHeight: body.clientHeight - Number.parseFloat(bodyStyle.paddingTop) - Number.parseFloat(bodyStyle.paddingBottom), bodyScrolls: body.scrollHeight > body.clientHeight,
        historyHeight: element.closest('.thread-pane').querySelector('.thread-stage').getBoundingClientRect().height };
    });
    assert.ok(geometry.panelBottom <= geometry.paneBottom + 1 && geometry.panelBottom <= geometry.composerTop + 1, `${label}: search stays inside its actual history allocation`);
    assert.ok(geometry.pagingBottom <= geometry.panelBottom + 1 && geometry.hit, `${label}: actual pager is visible and receives pointer events`);
    assert.ok(geometry.bodyHeight > 20 && geometry.bodyScrolls, `${label}: results have a nonzero independent scroll viewport`);
    assert.ok(geometry.historyHeight >= 79, `${label}: search does not erase the ordinary history viewport`);
    const body = panel().locator('.cached-search-body'); await body.focus(); await page.keyboard.press("End");
    // Keyboard dispatch resolves before Chromium finishes the resulting scroll.
    // Wait for the actual focused viewport, without assigning its scroll position.
    await page.waitForFunction(() => {
      const element = document.querySelector('.cached-search-body');
      return element === document.activeElement && element.scrollTop > 0;
    });
    assert.ok(await body.evaluate(element => element.scrollTop) > 0, `${label}: keyboard scroll reaches results without moving the pager under the composer`);
    assert.equal(await page.locator('.composer-file-toolbar .composer-disclosure').getAttribute('aria-expanded'), "true", `${label}: file composer remains expanded`);
  }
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
  await composer.focus();
  await page.keyboard.press("Control+f");
  await ready();
  assert.equal(await query().evaluate(element => element === document.activeElement), true);
  await page.keyboard.press("Escape");
  await panel().waitFor({ state: "hidden" });
  assert.equal(await page.locator(".thread-search-button").evaluate(element => element === document.activeElement), true);
  await openPanel();
  await composer.focus();
  await page.keyboard.press("Escape");
  await panel().waitFor({ state: "hidden" });
  assert.equal(await composer.inputValue(), draft);
  assert.equal(await page.locator(".thread-search-button").evaluate(element => element === document.activeElement), true);
  await openPanel();
  const beforeEmpty = (await searches()).length;
  await query().fill("  "); await submit().click(); assert.equal((await searches()).length, beforeEmpty, "empty queries issue no read");
  const date = panel().getByLabel("Messages through date", { exact: true });
  const findDate = panel().getByRole("button", { name: "Find by date", exact: true });
  assert.equal(await findDate.isDisabled(), true);
  await date.fill("2024-02-29");
  const dateHistoryCount = (await histories()).length;
  await findDate.click(); await ready();
  const dateRequest = (await searches()).at(-1).params;
  assert.equal(dateRequest.query, "before:2024-03-01");
  assert.equal(dateRequest.offset, 0); assert.equal(dateRequest.context, null);
  assert.equal(dateRequest.thread.topicId, "forum-remote");
  assert.equal(await query().inputValue(), "");
  const dateHit = await results().first().getAttribute("data-result-id");
  await results().first().click(); await ready();
  await page.waitForFunction(id => document.activeElement?.getAttribute("data-message-id") === id, dateHit);
  assert.equal((await opens()).at(-1).params.messageId, dateHit);
  assert.equal((await histories()).length, dateHistoryCount, "date browsing opens the original cached message without fetching native history");
  await button("Back to latest saved messages").click();
  await page.locator('.thread-search-target').waitFor({ state: "hidden" });
  await search("saved before:bad");
  await panel().getByText("Ignored filters:", { exact: false }).waitFor();
  assert.equal(await panel().locator('mark').first().textContent(), "😀");
  assert.equal(await panel().locator('script').count(), 0);
  assert.match(await results().first().textContent(), /<script>/);
  const firstSearch = (await searches()).at(-1).params;
  assert.equal(firstSearch.context, null); assert.equal(firstSearch.offset, 0); assert.equal(firstSearch.limit, 32);
  assert.equal(firstSearch.thread.topicId, "forum-remote");
  await checkContainedLayout("desktop with prepared-file caption");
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
  await checkNamedPalettes({page,screenshotDir});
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
  await search("saved long");
  const localeSearches = (await searches()).length;
  await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru", theme: "light", accent: "#ffffff" }));
  await panel().getByRole("heading", { name: "Поиск в сохранённых сообщениях", exact: true }).waitFor();
  assert.equal((await searches()).length, localeSearches); assert.match(await results().first().textContent(), /Saved hit/);
  await page.setViewportSize({ width: 390, height: 844 });
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), true);
  assert.equal(await panel().evaluate(element => element.scrollWidth <= element.clientWidth + 1), true);
  await checkContainedLayout("mobile RU long results with expanded files");
  await button("Загрузить ещё сохранённые сообщения").click();
  await page.waitForFunction(() => document.querySelectorAll('.cached-search-results [data-result-id]').length === 64);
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
  // An expanded outbox + unknown result + reply + 150px text draft must not
  // shrink the file group out of existence. Exercise actual pointer/focus paths.
  const previousPreferences = await page.evaluate(() => structuredClone(window.actionFixture.preferences().preferences));
  const outboxBeforeControl = page.locator('.composer-outbox > .composer-disclosure');
  const outboxBefore = await outboxBeforeControl.count() ? await outboxBeforeControl.getAttribute('aria-expanded') : null;
  async function reachable(control, click = true) {
    await control.scrollIntoViewIfNeeded();
    if (click) await control.click(); else await control.focus();
    assert.equal(await control.evaluate(element => {
      const box = element.getBoundingClientRect(), hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
      return document.activeElement === element && (hit === element || element.contains(hit));
    }), true, "real control is focused and receives pointer events after ordinary nested scrolling");
  }
  await page.evaluate(() => window.actionFixture.crowdedComposer({ accountId: "Alpha", chatId: "chat", topicId: "forum-remote" }, true));
  try {
    await page.waitForFunction(() => document.querySelectorAll('.composer-outbox-list > li').length === 12);
    for (const [width, height, locale] of [[1280, 900, "en"], [375, 667, "ru"]]) {
      await page.evaluate(locale => window.actionFixture.externalPreferences({ locale }), locale);
      await page.setViewportSize({ width, height }); await page.waitForFunction(locale => document.documentElement.lang === locale, locale);
      assert.equal(await panel().count(), 0, "crowded composer exists before search is mounted");
      const searchButton = page.locator('.thread-header').getByRole("button", { name: locale === "ru" ? "Поиск в сохранённых сообщениях" : "Search saved messages", exact: true });
      await searchButton.scrollIntoViewIfNeeded();
      assert.equal(await searchButton.evaluate(element => {
        const box = element.getBoundingClientRect(), hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        const composer = element.closest('.thread-column').querySelector('.thread-composer');
        return (hit === element || element.contains(hit)) && box.bottom <= composer.getBoundingClientRect().top;
      }), true, "ordinary crowded composer cannot cover the Search entry point");
      await searchButton.click(); await ready();
      await panel().locator('.cached-search-form input').fill("saved long"); await panel().locator('.cached-search-form button').click(); await ready();
      await checkContainedLayout(`${width}×${height}/${locale} crowded composer`);
      const count = await results().count();
      await button(locale === "ru" ? "Загрузить ещё сохранённые сообщения" : "Load more saved messages").click();
      await page.waitForFunction(count => document.querySelectorAll('.cached-search-results [data-result-id]').length === count + 32, count);
      const title = page.locator('.thread-heading h2'); await title.scrollIntoViewIfNeeded();
      assert.equal(await title.evaluate(element => {
        const box = element.getBoundingClientRect(), hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return box.width >= 160 && (hit === element || element.contains(hit));
      }), true, "bounded toolbar keeps the real topic title reachable");
      const auxiliary = page.locator('.composer-auxiliary');
      assert.equal(await auxiliary.evaluate(element => element.scrollHeight > element.clientHeight), true);
      async function fixedMessageForm() {
        assert.equal(await composer.evaluate(element => {
          const box = element.getBoundingClientRect(), parent = element.closest('.thread-composer').getBoundingClientRect();
          const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
          return box.top >= parent.top && box.bottom <= parent.bottom + 1 && box.top >= 0 && box.bottom <= innerHeight && hit === element;
        }), true, "message form stays visible and unobstructed while its auxiliary content scrolls");
      }
      await fixedMessageForm();
      const outbox = page.locator('.composer-outbox > .composer-disclosure'); await reachable(outbox, false);
      await fixedMessageForm();
      assert.equal(await outbox.getAttribute('aria-expanded'), "true");
      assert.equal(await page.locator('.composer-warning').filter({ hasText: locale === "ru" ? "Отправка уже могла быть принята" : "Your send may have been accepted" }).count(), 1);
      await page.locator('.composer-reply').scrollIntoViewIfNeeded();
      assert.ok((await page.locator('.composer-reply').boundingBox()).height > 20);
      const fileCaption = page.locator('.composer-file-review textarea'); await reachable(fileCaption);
      await fixedMessageForm();
      assert.equal(await fileCaption.inputValue(), caption);
      assert.ok((await page.locator('.composer-file-panel').boundingBox()).height >= 52, "file group retains a usable actual caption viewport");
      await reachable(composer); assert.ok((await composer.boundingBox()).height >= 145, "long draft is rendered at its real 150px limit");
      assert.match(await composer.inputValue(), /Long preserved draft line 31/);
      if (screenshotDir) await page.screenshot({ path: join(screenshotDir, `cached-search-crowded-composer-${width}.png`), fullPage: true });
      await panel().getByRole("button", { name: locale === "ru" ? "Закрыть поиск" : "Close search", exact: true }).click(); await panel().waitFor({ state: "hidden" });
    }
  } finally {
    await page.evaluate(preferences => {
      window.actionFixture.crowdedComposer({ accountId: "Alpha", chatId: "chat", topicId: "forum-remote" }, false);
      window.actionFixture.externalPreferences(preferences);
    }, previousPreferences);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.waitForFunction(() => document.querySelectorAll('.composer-outbox-list > li').length <= 1);
    const outbox = page.locator('.composer-outbox > .composer-disclosure');
    if (outboxBefore !== "true" && await outbox.count() && await outbox.getAttribute('aria-expanded') === "true") await outbox.click();
    if (await panel().count()) await closePanel();
  }
  assert.equal(await composer.inputValue(), draft); assert.equal(await page.getByRole("textbox", { name: "File caption", exact: true }).inputValue(), caption);
  assert.equal((await page.evaluate(() => window.actionFixture.sends())).length, initialSends);
  assert.equal((await page.evaluate(() => window.actionFixture.calls())).length, initialMutations);
  const historyCalls = await histories();
  assert.equal(historyCalls.filter(call => call.params.window.kind === "refresh").length, 1, "only the explicit Refresh regression uses native-capable history");
  assert.ok(historyCalls.every(call => ["latest", "refresh"].includes(call.params.window.kind)), "search/focus/scroll/back never issues automatic older or gap-fill requests");
}
