import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkPersistentAudio({ page, scope, ready, screenshotDir }) {
  const dialog = page.locator(".cached-media-viewer");
  const bar = page.locator(".persistent-audio");
  const player = bar.locator("audio");
  const row = id => page.locator(`[data-message-id="viewer-${id}"]`);
  const button = (parent, name) => parent.getByRole("button", { name, exact: true });
  const calls = () => page.evaluate(() => window.actionFixture.viewerCalls());
  const closes = () => page.evaluate(() => window.actionFixture.viewerCloses());
  const resources = () => page.evaluate(() => window.actionFixture.viewerResourceStats());
  const release = () => page.evaluate(() => window.actionFixture.releaseViewerClose());
  async function close() {
    await bar.waitFor({ state: "hidden" });
    await page.waitForFunction(() => window.actionFixture.viewerLive() === 0);
  }
  async function openViewer(id, play = false) {
    await ready();
    const scroll = page.locator(".thread-scroll");
    await scroll.focus(); await page.keyboard.press("End");
    await button(row(id), "Open saved media").click();
    await page.waitForFunction(() => document.querySelector(".cached-media-viewer audio")?.readyState >= 1);
    if (play) {
      await dialog.locator("audio").evaluate(audio => {
        audio.playbackRate = 0.25;
        audio.dataset.persistentFixture = "original";
      });
      await dialog.locator("audio").focus(); await page.keyboard.press("Space");
      await page.waitForFunction(() => {
        const audio = document.querySelector(".cached-media-viewer audio");
        return audio && !audio.paused && audio.currentTime > 0;
      });
    }
  }
  async function open(id, play = false) {
    await openViewer(id, play);
    const before = await resources();
    await button(dialog, "Keep in audio player").click();
    await dialog.waitFor({ state: "hidden" });
    await player.waitFor();
    assert.deepEqual(await resources(), before, "handoff preserves the already loaded media resource");
  }
  const preferences = await page.evaluate(() => structuredClone(window.actionFixture.preferences().preferences));
  try {
    const first = (await calls()).length, firstClose = (await closes()).length;
    await open("voice-first", true);
    assert.equal(await player.getAttribute("data-persistent-fixture"), "original");
    assert.equal(await player.evaluate(audio => !audio.paused && audio.currentTime > 0), true);
    await player.focus(); await page.keyboard.press("Space");
    await player.evaluate(audio => { audio.currentTime = 0.45; });
    await page.waitForFunction(() => document.querySelector(".persistent-audio audio")?.seeking === false);
    const source = await player.getAttribute("src");
    await page.evaluate(accountId => window.actionFixture.viewerAudioChange({ kind: "accountSignOutInvalidated", accountId }), scope.accountId);
    assert.equal(await player.getAttribute("src"), source, "a sign-out review notice leaves the retained source playing");
    assert.equal((await calls()).length, first + 1);
    assert.equal((await closes()).length, firstClose);
    await button(page, "Beta, Fixture, connected").click();
    await page.locator(".chat-row").filter({ hasText: "Beta chat" }).click();
    assert.equal(await player.getAttribute("src"), source);
    assert.equal(await player.evaluate(audio => audio.paused && Math.abs(audio.currentTime - 0.45) < 0.01), true);
    await player.focus(); await page.keyboard.press("Space");
    await page.waitForFunction(() => {
      const audio = document.querySelector(".persistent-audio audio");
      return audio && audio.currentTime > 0.5;
    });
    await page.evaluate(() => window.actionFixture.viewerUnrelated("Alpha"));
    await page.waitForFunction(() => [...document.querySelectorAll(".persistent-audio button")]
      .some(element => element.getAttribute("aria-label") === "Next track" && !element.disabled));
    assert.equal(await player.getAttribute("src"), source, "untargeted edits preserve the authorized track");
    assert.equal((await calls()).length, first + 1, "no playback or scoped playlist IO was replayed on chat switch or invalidation");

    await page.evaluate(() => window.actionFixture.holdViewerClose());
    await button(bar, "Next track").click();
    await page.waitForFunction(count => window.actionFixture.viewerCloses().length === count + 1, firstClose);
    assert.equal((await calls()).length, first + 1);
    await release();
    await bar.getByText("Synthetic audio voice-second.wav", { exact: true }).waitFor();
    await page.waitForFunction(() => document.querySelector(".persistent-audio audio")?.readyState >= 1);
    assert.equal(await player.evaluate(audio => audio.paused && !audio.autoplay), true);
    assert.equal(await button(bar, "Next track").isDisabled(), true, "spoiler remains a boundary");
    const navigation = (await calls()).slice(first + 1);
    assert.equal(navigation.length, 1);
    assert.deepEqual(navigation[0].params.thread, scope);
    assert.equal(navigation[0].params.selection.messageId, "viewer-voice-second");
    await button(bar, "Show in chat").click();
    await page.getByRole("heading", { name: "Alpha Remote <topic>", exact: true }).waitFor();
    await row("voice-second").and(page.locator(".thread-search-target")).waitFor();
    assert.equal((await calls()).length, first + 2, "returning to the owner never reopens media");

    await page.setViewportSize({ width: 375, height: 667 });
    await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru" }));
    await button(bar, "Закрыть плеер").waitFor();
    assert.equal(await bar.evaluate(element => element.scrollWidth <= element.clientWidth), true);
    const box = await player.boundingBox();
    assert.ok(box && box.width > 250 && box.height >= 32 && box.x >= 0 && box.x + box.width <= 375);
    if (screenshotDir) await page.screenshot({path:join(screenshotDir,"persistent-audio-russian-375.png")});
    await button(bar, "Закрыть плеер").click(); await close();
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "en" }));
    await page.waitForFunction(() => document.documentElement.lang === "en");

    for (const change of [
      { kind: "accountSignOutStarted", accountId: scope.accountId },
      { kind: "chatInvalidated", accountId: scope.accountId, chatId: scope.chatId },
    ]) {
      await openViewer("voice-first");
      const keep = button(dialog, "Keep in audio player");
      await keep.waitFor();
      await page.evaluate(accountId => window.actionFixture.viewerAudioChange({ kind: "accountSignOutInvalidated", accountId }), scope.accountId);
      assert.equal(await keep.isVisible(), true, "ordinary review invalidation leaves the original audio available for handoff");
      await page.evaluate(change => window.actionFixture.viewerAudioChange({ ...change, accountId: "Beta" }), change);
      assert.equal(await keep.isVisible(), true);
      const before = (await calls()).length;
      await page.evaluate(change => window.actionFixture.viewerAudioChange(change), change);
      await dialog.getByText("The cached viewer is no longer available. Close it and open the attachment again.", { exact: true }).waitFor();
      assert.equal(await keep.count(), 0, "an invalidated viewer cannot hand off audio");
      assert.equal(await dialog.locator("audio").count(), 0);
      await close();
      assert.equal((await calls()).length, before);
      await button(dialog, "Close viewer").click();
    }

    for (const change of [
      { kind: "historyClear", accountId: scope.accountId, chatId: scope.chatId },
      { kind: "accountSignOutStarted", accountId: scope.accountId },
      { kind: "appLockChanged" },
      { kind: "reset" },
    ]) {
      await open("voice-first");
      const before = (await calls()).length;
      await page.evaluate(change => window.actionFixture.viewerAudioChange(change), change);
      await close();
      assert.equal((await calls()).length, before);
    }
    await open("music-first");
    const beforeChanged = (await calls()).length;
    await page.evaluate(accountId => window.actionFixture.viewerTargetChanged(accountId, "viewer-music-first"), scope.accountId);
    await close();
    assert.equal((await calls()).length, beforeChanged, "a scoped attachment change disposes the retained source without reopening it");

    await open("voice-first");
    await page.evaluate(accountId => window.actionFixture.accountPhase(accountId, "stopped"), scope.accountId);
    await close();
    await page.evaluate(accountId => window.actionFixture.accountPhase(accountId, "running"), scope.accountId);

    await button(page, "Whole chat").click();
    await open("voice-first", true);
    assert.deepEqual((await calls()).at(-1).params.thread, { ...scope, topicId: null });
    const topicReads = await page.evaluate(() => ({
      cached: window.actionFixture.getTopicCalls().length, listings: window.actionFixture.topicCalls().length,
    }));
    const beforeRemovedTopic = (await calls()).length;
    await page.evaluate(scope => window.actionFixture.removeTopic(scope.accountId, scope.topicId), scope);
    await close();
    await row("voice-first").waitFor();
    assert.equal((await calls()).length, beforeRemovedTopic, "a removed topic cannot reopen audio from the surviving parent row");
    assert.deepEqual(await page.evaluate(before => ({
      cached: window.actionFixture.getTopicCalls().slice(before.cached), listings: window.actionFixture.topicCalls().length,
    }), topicReads), {
      cached: [{ method: "getChatTopic", params: { thread: scope } }], listings: topicReads.listings,
    });
    // Restore the synthetic topic for the rest of the viewer fixture.
    await button(page, "Topics").click();
    const picker = page.locator(".topic-picker");
    await button(picker, "Refresh topics").click();
    await button(picker, "Open topic Alpha Remote <topic>").click();
    await picker.waitFor({ state: "hidden" });

    await open("voice-first");
    await page.evaluate(() => window.actionFixture.holdViewerClose());
    const closeCount = (await closes()).length, openCount = (await calls()).length;
    await button(bar, "Next track").click();
    await page.waitForFunction(count => window.actionFixture.viewerCloses().length === count + 1, closeCount);
    await page.evaluate(scope => window.actionFixture.viewerTargetChanged(scope.accountId, "viewer-voice-first", true), scope);
    await bar.waitFor({ state: "hidden" });
    await release(); await close();
    assert.equal((await calls()).length, openCount, "late Close cannot open a neighbor after the origin changes");
    const final = await resources();
    assert.equal(final.created, final.disposed);
    assert.equal(final.unsafeRevocations, 0);
  } finally {
    await release();
    if (await bar.isVisible()) await button(bar, /^(Close player|Закрыть плеер)$/).click();
    await page.setViewportSize({width:1280,height:900});
    await page.evaluate(preferences => window.actionFixture.externalPreferences(preferences), preferences);
  }
}
