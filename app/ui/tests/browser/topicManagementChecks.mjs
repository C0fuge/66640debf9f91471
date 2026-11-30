import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkTopicManagement({ page, screenshotDir, showFiles, chooseTopic }) {
  const picker = () => page.locator('.topic-picker'), management = () => picker().locator('.topic-management');
  const button = name => picker().getByRole("button", { name, exact: true });
  const title = () => management().getByRole("textbox", { name: "New topic title", exact: true });
  const color = () => management().getByRole("combobox", { name: "Topic colour", exact: true });
  const target = () => management().getByRole("combobox", { name: "Topic to manage", exact: true });
  const calls = () => page.evaluate(() => window.actionFixture.topicManagementCalls());
  const heading = () => page.locator('.thread-heading h2');
  const composer = page.locator('.composer-form textarea'), caption = page.locator('.composer-file-review textarea');
  const preferences = await page.evaluate(() => structuredClone(window.actionFixture.preferences().preferences));
  const originalDraft = await composer.inputValue(), originalCaption = await caption.inputValue(), initialHeading = await heading().textContent();
  const sends = (await page.evaluate(() => window.actionFixture.sends())).length;
  const idle = (label = "Refresh topics") => page.waitForFunction(label => {
    const button = [...document.querySelectorAll('.topic-picker button')].find(element => element.textContent === label);
    return button && !button.disabled;
  }, label);
  async function open() { await page.getByRole("button", { name: "Topics", exact: true }).click(); await idle(); }
  async function close() { await button("Close topics").click(); await picker().waitFor({ state: "hidden" }); }
  async function remote() {
    await button("Refresh topics").click(); await idle();
    while (await button("Load more topics").count()) { if (await button("Load more topics").isDisabled()) break; await button("Load more topics").click(); await idle(); }
  }
  async function confirmed() { await management().locator('.topic-management-result').waitFor(); await idle(); }
  async function pointerTarget(control) {
    await control.scrollIntoViewIfNeeded();
    assert.equal(await control.evaluate(element => {
      const rect = element.getBoundingClientRect(), hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
      return hit === element || element.contains(hit);
    }), true, "actual management control receives pointer events inside the scrolling dialog");
  }
  await page.evaluate(() => window.actionFixture.enableTopicManagement());
  try {
    await open(); await title().fill("Prepared topic draft");
    assert.equal(await button("Create topic").isDisabled(), true, "cached browsing never issues management proof");
    await page.evaluate(() => window.actionFixture.topicProofsEnabled(false)); await remote();
    assert.equal(await button("Create topic").isDisabled(), true, "a successful remote page without proof still browses but cannot mutate");
    assert.ok(await picker().locator('.topic-choice').count() > 0);
    await page.evaluate(() => window.actionFixture.topicProofsEnabled(true)); await remote();
    await title().fill("😀".repeat(33)); assert.equal(await button("Create topic").isDisabled(), true);
    await management().getByText("Use a nonblank title of at most 128 UTF-8 bytes.", { exact: true }).waitFor();
    await title().fill("😀".repeat(32)); assert.equal(await button("Create topic").isDisabled(), false);
    const createdTitle = "Planning <native> 😀";
    await title().fill(createdTitle);
    assert.deepEqual(await color().locator('option').evaluateAll(options => options.map(option => Number(option.value))), [0x6fb9f0, 0xffd67e, 0xcb86db, 0x8eee98, 0xff93b2, 0xfb6f5f]);
    await color().selectOption(String(0xffd67e)); await title().press("Enter"); await confirmed();
    const create = (await calls()).at(-1); assert.equal(create.method, "createChatTopic");
    assert.equal(create.params.title, createdTitle); assert.equal(create.params.iconColor, 0xffd67e); assert.equal(create.params.thread.topicId, null);
    assert.equal(typeof create.params.actionContext, "string"); assert.equal(Object.keys(create.params).length, 4);
    assert.equal(await heading().textContent(), initialHeading, "creation does not switch topic implicitly");
    assert.equal(await composer.inputValue(), originalDraft); assert.equal(await caption.inputValue(), originalCaption);
    assert.equal(await button("Create topic").isDisabled(), true, "proof is consumed even after confirmed success");
    assert.equal((await picker().textContent()).includes("topic-proof-"), false);
    const created = (await page.evaluate(() => window.actionFixture.managedTopics("Alpha"))).find(row => row.title === createdTitle);
    assert.equal(created.unreadCount, "7", "successful result is actual observed metadata rather than UI defaults");
    await page.evaluate(id => window.actionFixture.seedManagedMessage("Alpha", id), created.thread.topicId);
    await button("Open confirmed topic").click(); await picker().waitFor({ state: "hidden" });
    await page.getByRole("heading", { name: createdTitle, exact: true }).waitFor();
    await page.getByText("Observed cached message for new topic", { exact: true }).waitFor();
    await page.waitForFunction(() => !document.querySelector('.composer-form textarea').disabled); await composer.fill("Created topic text draft");
    await showFiles(); assert.equal(await caption.inputValue(), ""); await caption.fill("Created topic prepared-file caption");
    const keepDraft = async () => { assert.equal(await composer.inputValue(), "Created topic text draft"); assert.equal(await caption.inputValue(), "Created topic prepared-file caption"); };
    await open(); await remote(); await target().selectOption(created.thread.topicId);
    const renamed = "Renamed <literal> topic 😀";
    await management().getByRole("textbox", { name: "Topic title", exact: true }).fill(renamed);
    await button("Rename topic").click(); await confirmed(); assert.deepEqual((await calls()).at(-1).params.patch, { title: renamed }); await keepDraft();
    for (const [label, patch] of [["Close topic", { closed: true }], ["Reopen topic", { closed: false }]]) {
      await remote(); await target().selectOption(created.thread.topicId); await button(label).click(); await confirmed();
      assert.deepEqual((await calls()).at(-1).params.patch, patch); await keepDraft();
      await page.waitForFunction(closed => document.querySelector('.composer-form textarea').disabled === closed, patch.closed);
    }
    for (const [label, pinned] of [["Pin topic", true], ["Unpin topic", false]]) {
      await remote(); await target().selectOption(created.thread.topicId); await button(label).click(); await confirmed();
      assert.equal((await calls()).at(-1).params.pinned, pinned); assert.equal((await calls()).at(-1).method, "pinChatTopic"); await keepDraft();
    }
    for (const [label, hidden] of [["Hide General topic", true], ["Show General topic", false]]) {
      await remote(); await target().selectOption("1"); await button(label).click(); await confirmed();
      assert.deepEqual((await calls()).at(-1).params.patch, { hidden }); assert.equal((await calls()).at(-1).params.thread.topicId, "1"); await keepDraft();
    }
    // A definite native refusal preserves an editable draft; another action still
    // requires a new actual page proof, without interpreting capability as rights.
    await remote(); await title().fill("Refused draft"); await page.evaluate(() => window.actionFixture.nextTopicMutation("reject"));
    await button("Create topic").click(); await idle();
    assert.equal(await title().inputValue(), "Refused draft"); assert.equal(await management().locator('.topic-management-unknown').count(), 0);
    assert.equal(await button("Create topic").isDisabled(), true);
    await remote(); const unknownTitle = "Ambiguous <same title> 😀"; await title().fill(unknownTitle); await color().selectOption(String(0xfb6f5f));
    await page.evaluate(() => window.actionFixture.nextTopicMutation("unknown")); await button("Create topic").click(); await idle();
    await management().getByText("The topic may have been created. Reloading or finding the same title cannot confirm this request.", { exact: true }).waitFor();
    const unknownCount = (await calls()).length;
    assert.equal(await title().inputValue(), unknownTitle); assert.equal(await color().inputValue(), String(0xfb6f5f));
    assert.equal(await button("Open confirmed topic").count(), 0); assert.equal(await button("Create topic").isDisabled(), true);
    assert.equal(await management().getByRole("button", { name: /retry/i }).count(), 0);
    await remote();
    assert.ok((await page.evaluate(() => window.actionFixture.managedTopics("Alpha"))).some(row => row.title === unknownTitle), "the fixture really committed before losing the create response");
    assert.equal(await button("Open confirmed topic").count(), 0); assert.equal(await button("Create topic").isDisabled(), true);
    assert.equal((await calls()).length, unknownCount, "reload and same-title observation do not replay or identify the unknown creation");
    await close(); await open(); assert.equal(await title().inputValue(), unknownTitle);
    await remote(); await button("Start a separate creation").click(); await button("Create a separate topic").click(); await confirmed();
    assert.equal((await calls()).length, unknownCount + 1); assert.equal((await calls()).at(-1).params.title, unknownTitle);
    assert.equal((await page.evaluate(() => window.actionFixture.managedTopics("Alpha"))).filter(row => row.title === unknownTitle).length, 2, "only the separate explicit intention creates another native topic");
    // Own cache events arrive before this held reply. Locale changes relabel the
    // pending form, while neither one invalidates its actual native result.
    await remote(); await target().selectOption(created.thread.topicId); await page.evaluate(() => window.actionFixture.nextTopicMutation("hold"));
    const beforeHeld = (await calls()).length; await button("Close topic").click();
    await page.waitForFunction(count => window.actionFixture.topicManagementCalls().length === count + 1, beforeHeld);
    await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru" }));
    await management().getByText("Выполняется действие с темой…", { exact: true }).waitFor();
    assert.equal((await calls()).length, beforeHeld + 1); await page.evaluate(() => window.actionFixture.releaseTopicMutation());
    await management().getByText("Действие с темой подтверждено. Перед следующим действием обновите темы с сервера.", { exact: true }).waitFor();
    await page.setViewportSize({ width: 375, height: 667 });
    const geometry = await picker().evaluate(element => { const box = element.getBoundingClientRect(); return { left: box.left, right: box.right, top: box.top, bottom: box.bottom,
      inside: element.scrollWidth <= element.clientWidth + 1, scrolls: element.scrollHeight > element.clientHeight }; });
    assert.ok(geometry.left >= 0 && geometry.right <= 376 && geometry.top >= 0 && geometry.bottom <= 668 && geometry.inside && geometry.scrolls);
    const newTitle = management().getByRole("textbox", { name: "Название новой темы", exact: true });
    await pointerTarget(newTitle); await newTitle.click(); assert.equal(await newTitle.evaluate(element => element === document.activeElement), true);
    assert.equal(await newTitle.inputValue(), unknownTitle);
    const refreshed = button("Обновить темы"); await pointerTarget(refreshed); await refreshed.click(); await idle("Обновить темы");
    while (await button("Загрузить ещё темы").count()) { await button("Загрузить ещё темы").click(); await idle("Обновить темы"); }
    await management().getByRole("combobox", { name: "Тема для управления", exact: true }).selectOption(created.thread.topicId);
    const reopen = button("Открыть тему снова"); await pointerTarget(reopen); await reopen.click();
    await management().getByText("Действие с темой подтверждено. Перед следующим действием обновите темы с сервера.", { exact: true }).waitFor(); await keepDraft();
    if (screenshotDir) await page.screenshot({ path: join(screenshotDir, "topic-management-russian-short-mobile.png"), fullPage: true });
    await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "en" })); await idle(); await page.setViewportSize({ width: 1280, height: 900 });
    // Closing/reopening a pending create keeps actual admission, invalidates its
    // receipt even for identical IDs, and retains its uncertain origin form.
    await remote(); await title().fill("Late create after disposal"); await page.evaluate(() => window.actionFixture.nextTopicMutation("hold"));
    await button("Create topic").click(); await close(); await page.getByRole("button", { name: "Topics", exact: true }).click();
    await title().waitFor(); assert.equal(await button("Refresh topics").isDisabled(), true);
    await page.evaluate(() => window.actionFixture.releaseTopicMutation()); await idle();
    assert.equal(await button("Open confirmed topic").count(), 0); assert.equal(await title().inputValue(), "Late create after disposal");
    await management().getByText("The topic may have been created. Reloading or finding the same title cannot confirm this request.", { exact: true }).waitFor();
    await remote(); await button("Start a separate creation").click(); await title().fill("Late create after original run");
    await page.evaluate(() => window.actionFixture.nextTopicMutation("hold")); await button("Create a separate topic").click();
    await page.evaluate(() => window.actionFixture.revokeTopicRun("Alpha")); await page.evaluate(() => window.actionFixture.releaseTopicMutation()); await idle();
    assert.equal(await button("Open confirmed topic").count(), 0); assert.equal(await heading().textContent(), renamed); await keepDraft();
    await remote(); await button("Start a separate creation").click(); await title().fill("Well-shaped mismatched colour");
    const submittedColor = await color().inputValue(); await page.evaluate(() => window.actionFixture.nextTopicMutation("wrongColor"));
    await button("Create a separate topic").click(); await idle();
    assert.equal(await button("Open confirmed topic").count(), 0, "a valid-looking result with the wrong color is not a creation receipt");
    assert.equal(await color().inputValue(), submittedColor); assert.equal(await title().inputValue(), "Well-shaped mismatched colour");
    await management().getByText("The topic may have been created. Reloading or finding the same title cannot confirm this request.", { exact: true }).waitFor();
    // Capability loss and pending/failed registration never admit management.
    await close(); await page.evaluate(() => { window.actionFixture.capability("topics.manage", false); window.actionFixture.capability("topics.pin", false); });
    await open(); assert.equal(await button("Create topic").isDisabled(), true);
    await management().getByText("Topic management is unavailable for this account right now.", { exact: true }).waitFor(); await close();
    await page.evaluate(() => { window.actionFixture.capability("topics.manage", true); window.actionFixture.capability("topics.pin", true); window.actionFixture.subscriptionMode("hold"); });
    const beforeWatch = (await calls()).length; await page.getByRole("button", { name: "Topics", exact: true }).click();
    await picker().getByText("Watching account changes…", { exact: true }).waitFor(); assert.equal(await button("Create topic").isDisabled(), true);
    await close(); await page.evaluate(() => window.actionFixture.releaseSubscriptions()); assert.equal((await calls()).length, beforeWatch);
    await page.evaluate(() => window.actionFixture.subscriptionMode("error")); await page.getByRole("button", { name: "Topics", exact: true }).click();
    await picker().getByText("Could not watch account changes. Close and reopen topics.", { exact: true }).waitFor(); assert.equal(await button("Create topic").isDisabled(), true); await close();
    await page.evaluate(() => window.actionFixture.subscriptionMode("normal"));
    assert.equal(await page.locator('.thread-composer').locator('.composer-file-toolbar .composer-disclosure').getAttribute('aria-expanded'), "true"); await keepDraft();
    assert.equal((await page.evaluate(() => window.actionFixture.sends())).length, sends, "topic actions never send messages or import drafts");
    if (screenshotDir) { await open(); await remote(); await page.screenshot({ path: join(screenshotDir, "topic-management-desktop.png"), fullPage: true }); await close(); }
    await chooseTopic(initialHeading); await showFiles();
    assert.equal(await composer.inputValue(), originalDraft); assert.equal(await caption.inputValue(), originalCaption, "the original full-thread file draft remains independent of created-topic drafts");
  } finally {
    await page.evaluate(preferences => { window.actionFixture.releaseTopicMutation(); window.actionFixture.releaseSubscriptions(); window.actionFixture.subscriptionMode("normal");
      window.actionFixture.topicProofsEnabled(true); window.actionFixture.externalPreferences(preferences); }, preferences);
    await page.setViewportSize({ width: 1280, height: 900 });
  }
}
