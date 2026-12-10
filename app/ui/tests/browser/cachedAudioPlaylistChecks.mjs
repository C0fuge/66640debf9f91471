import assert from "node:assert/strict";

// Exercise real Chromium decoder and native controls on the existing synthetic
// WAV transport, including the actual old session's held Close acknowledgement.
export async function checkCachedAudioPlaylist({ page, scope, ready }) {
  const dialog = page.locator(".cached-media-viewer");
  const audio = () => dialog.locator("audio");
  const button = name => dialog.getByRole("button", { name, exact: true });
  const row = id => page.locator(`[data-message-id="viewer-${id}"]`);
  const calls = () => page.evaluate(() => window.actionFixture.viewerCalls());
  const closes = () => page.evaluate(() => window.actionFixture.viewerCloses());
  const resources = () => page.evaluate(() => window.actionFixture.viewerResourceStats());
  const loaded = () => page.waitForFunction(() => document.querySelector(".cached-media-viewer audio")?.readyState >= 1);
  const ended = () => page.waitForFunction(() => document.querySelector(".cached-media-viewer audio")?.ended === true);
  const name = id => dialog.getByText(`Synthetic audio ${id}.wav`, { exact: true });
  const scroller = page.locator(".thread-scroll");
  async function open(id) {
    await ready();
    await scroller.focus(); await page.keyboard.press("End");
    await row(id).getByRole("button", { name: "Open saved media", exact: true }).click();
    await name(id).waitFor(); await loaded();
  }
  async function close() {
    await button("Close viewer").click();
    await dialog.waitFor({ state: "hidden" });
    await page.waitForFunction(() => window.actionFixture.viewerLive() === 0);
  }
  async function play() { await audio().focus(); await page.keyboard.press("Space"); }
  async function heldNaturalClose() {
    const previous = (await closes()).length;
    await page.evaluate(() => window.actionFixture.holdViewerClose());
    await play();
    await page.waitForFunction(previous => window.actionFixture.viewerCloses().length === previous + 1, previous);
    await audio().waitFor({ state: "detached" });
    assert.equal(await page.evaluate(() => window.actionFixture.viewerLive()), 1);
  }
  const paused = () => audio().evaluate(node => node.controls && node.paused && !node.autoplay);

  await page.evaluate(scope => window.actionFixture.seedViewerAudioPlaylist(scope), scope);
  await open("voice-first");
  const first = (await calls()).length;
  assert.equal(await paused(), true);
  await audio().evaluate(node => node.dispatchEvent(new Event("ended")));
  assert.equal((await calls()).length, first, "opening audio and an artificial ended event cannot start a playlist");
  await button("Next track").click(); await name("voice-second").waitFor(); await loaded();
  assert.equal(await paused(), true, "choosing a neighbor before Play is still paused");
  assert.equal(await button("Next track").isDisabled(), true, "the next same-kind spoiler is a boundary");
  await button("Previous track").click(); await name("voice-first").waitFor(); await loaded();
  assert.equal(await paused(), true);
  assert.deepEqual((await calls()).slice(first).map(request => request.params.selection.messageId), ["viewer-voice-second", "viewer-voice-first"]);

  const beforeNatural = (await calls()).length, beforeBytes = (await resources()).sourceCalls;
  await heldNaturalClose();
  assert.equal((await calls()).length, beforeNatural, "natural completion waits for actual Close");
  assert.equal((await resources()).sourceCalls, beforeBytes, "no bytes are prefetched during playback or Close");
  await page.evaluate(() => window.actionFixture.releaseViewerClose());
  await name("voice-second").waitFor(); await ended();
  const automatic = (await calls()).slice(beforeNatural).map(request => request.params);
  assert.equal(automatic.length, 1, "the spoiler and another kind are not played");
  assert.deepEqual(automatic[0].thread, scope);
  assert.equal(automatic[0].selection.messageId, "viewer-voice-second");
  assert.equal(JSON.parse(automatic[0].galleryFingerprint)[7][0], "voice");
  await close();

  await open("music-first");
  const beforeMusic = (await calls()).length;
  await play(); await name("music-second").waitFor(); await ended();
  assert.deepEqual((await calls()).slice(beforeMusic).map(request => request.params.selection.messageId), ["viewer-music-second"]);
  await close();

  await open("voice-first");
  const beforeInvalidation = (await calls()).length;
  await audio().evaluate((element, accountId) => {
    element.addEventListener("playing", () => window.actionFixture.viewerUnrelated(accountId), { once: true });
  }, scope.accountId);
  await play(); await ended();
  assert.equal((await calls()).length, beforeInvalidation, "a history invalidation disarms playback even before a natural end");
  await close();

  await open("voice-first");
  const beforeStale = (await calls()).length;
  await heldNaturalClose();
  await page.evaluate(scope => {
    window.actionFixture.holdViewerHistory(scope);
    window.actionFixture.viewerTargetSpoiler(scope.accountId, "viewer-voice-second", true);
  }, scope);
  await page.waitForFunction(() => window.actionFixture.viewerHistoryHeld());
  await dialog.getByText("History changed during navigation. Wait for it to reload before choosing another attachment.", { exact: true }).waitFor();
  await page.evaluate(() => window.actionFixture.releaseViewerClose());
  await dialog.getByText("Opening saved attachment…", { exact: true }).waitFor({ state: "hidden" });
  assert.equal((await calls()).length, beforeStale, "an invalidated natural completion cannot open a newly spoiled target");
  assert.equal(await page.evaluate(() => window.actionFixture.viewerHistoryHeld()), true);
  await page.evaluate(() => window.actionFixture.releaseViewerHistory());
  await row("voice-second").locator(".thread-attachment-reveal").waitFor({ state: "attached" });
  await close();
  await page.evaluate(scope => window.actionFixture.viewerTargetSpoiler(scope.accountId, "viewer-voice-second", false), scope);

  await open("voice-first");
  const beforeReset = (await calls()).length;
  await heldNaturalClose();
  await page.evaluate(() => window.actionFixture.viewerReset());
  await dialog.waitFor({ state: "hidden" });
  await page.evaluate(() => window.actionFixture.releaseViewerClose());
  await page.waitForFunction(() => window.actionFixture.viewerLive() === 0);
  await ready();
  await page.waitForFunction(() => [...document.querySelectorAll('[data-message-id="viewer-voice-first"] button')]
    .some(element => element.textContent === "Open saved media" && !element.disabled));
  assert.equal((await calls()).length, beforeReset, "late Close from a reset viewer cannot advance the original playlist");

  await open("voice-after");
  const beforeMissing = (await calls()).length;
  await play();
  await dialog.getByText("This attachment is not saved here. Download it explicitly first, then open it again.", { exact: true }).waitFor();
  assert.equal(await audio().count(), 0);
  assert.deepEqual((await calls()).slice(beforeMissing).map(request => request.params.selection.messageId), ["viewer-voice-missing"],
    "missing bytes stop the natural chain without trying a later item");
  await close();
  const final = await resources();
  assert.equal(final.created, final.disposed);
  assert.equal(final.unsafeRevocations, 0);
}
