import assert from "node:assert/strict";
import { join } from "node:path";
import { ownsCachedFullscreen } from "./cachedFullscreenChecks.mjs";

export async function checkCachedGalleryActions({ page, scope, open, close, ready, screenshotDir }) {
  const viewer = page.locator(".cached-media-viewer");
  const button = name => viewer.getByRole("button", { name, exact: true });
  const forward = page.locator(".forward-message-dialog");
  const media = page.locator(".media-jobs-panel");
  const deletion = page.getByRole("dialog", { name: "Delete message", exact: true });
  const actions = (method) => page.evaluate(name => window.actionFixture.galleryActionCalls()
    .filter(call => call.method === name).map(call => call.params), method);
  const closeCount = () => page.evaluate(() => window.actionFixture.viewerCloses().length);
  const live = expected => page.waitForFunction(count => window.actionFixture.viewerLive() === count, expected);
  const holdClose = () => page.evaluate(() => window.actionFixture.holdViewerClose());
  const releaseClose = () => page.evaluate(() => window.actionFixture.releaseViewerClose());
  const desktop = () => page.setViewportSize({ width: 1280, height: 900 });
  const language = locale => page.evaluate(value => window.actionFixture.externalPreferences({ locale: value }), locale);

  assert.equal(await actions("startMediaSave").then(calls => calls.length), 0);
  await page.evaluate(() => window.actionFixture.galleryActions(true));
  try {
    await ready();
    await open("image");
    await button("Next attachment").click();
    await viewer.locator("video").waitFor();
    await button("Save a copy").waitFor();
    await button("Forward message").waitFor();
    await button("Delete message").waitFor();
    for (const [locale, width, height, labels] of [
      ["en", 1280, 900, ["Show in chat", "Save a copy", "Forward message", "Delete message"]],
      ["ru", 375, 667, ["Показать в чате", "Сохранить копию", "Переслать сообщение", "Удалить сообщение"]],
    ]) {
      await page.setViewportSize({ width, height });
      await language(locale);
      for (const label of labels) {
        const control = button(label);
        await control.waitFor();
        assert.equal(await control.evaluate(element => {
          const box = element.getBoundingClientRect();
          const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
          return box.width >= 44 && box.height >= 34 && box.left >= 0 && box.right <= innerWidth
            && box.top >= 0 && box.bottom <= innerHeight && (hit === element || element.contains(hit));
        }), true, label);
      }
      if (screenshotDir) await page.screenshot({path:join(screenshotDir,`cached-gallery-actions-${locale}-${width}.png`)});
    }
    await desktop();
    await language("en");
    await button("Full screen").click();
    await ownsCachedFullscreen(page);
    const historyCount = await page.evaluate(() => window.actionFixture.topicHistoryCalls().length);
    const closesBeforeShow = await closeCount();
    await holdClose();
    await button("Show in chat").click();
    await viewer.getByText("Closing saved attachment…", { exact: true }).waitFor();
    assert.equal(await closeCount(), closesBeforeShow + 1);
    assert.equal(await page.locator('[data-message-id="viewer-video"].thread-search-target').count(), 0);
    await live(1);
    await releaseClose();
    await viewer.waitFor({ state: "hidden" });
    await ownsCachedFullscreen(page, false);
    await page.waitForFunction(() => document.activeElement?.getAttribute("data-message-id") === "viewer-video");
    assert.equal(await page.evaluate(() => window.actionFixture.topicHistoryCalls().length), historyCount);
    await live(0);

    await open("album", 1);
    await button("Next attachment").click();
    await viewer.getByText("Nested cached video.fixture", { exact: true }).waitFor();
    await viewer.locator("video").waitFor();
    await holdClose();
    await button("Save a copy").click();
    await viewer.getByText("Closing saved attachment…", { exact: true }).waitFor();
    assert.equal(await media.count(), 0);
    assert.deepEqual(await actions("listMediaJobs"), []);
    await releaseClose();
    await media.getByText("Attachment 2", { exact: true }).waitFor();
    assert.equal(await viewer.count(), 0);
    assert.deepEqual(await actions("startMediaSave"), []);
    assert.equal(await media.getByRole("button", { name: "Download attachment", exact: true }).count(), 0);
    await media.getByRole("button", { name: "Save a new copy", exact: true }).click();
    await media.getByText("Choosing destination", { exact: true }).waitFor();
    const [save] = await actions("startMediaSave");
    assert.deepEqual(save, { thread: scope, messageId: "viewer-album", attachmentId: "video:4", sessionId: "gallery-save-session", requestKey: save.requestKey });
    await media.getByRole("button", { name: "Close panel", exact: true }).click();

    // A held native Close must never open a recipient review from the old row
    // when an original account observation is already ahead of a held History.
    await open("image");
    await viewer.locator("img").waitFor();
    await holdClose();
    await button("Forward message").click();
    await viewer.getByText("Closing saved attachment…", { exact: true }).waitFor();
    await page.evaluate(thread => {
      window.actionFixture.holdViewerHistory(thread);
      window.actionFixture.viewerReplaceOwner(thread.accountId);
    }, scope);
    await page.waitForFunction(() => window.actionFixture.viewerHistoryHeld());
    await releaseClose();
    await viewer.getByText("This saved attachment changed. Close the viewer and open it again.", { exact: true }).waitFor();
    assert.equal(await forward.count(), 0);
    assert.deepEqual(await actions("reviewMessageForward"), []);
    await close();
    await page.evaluate(accountId => {
      window.actionFixture.releaseViewerHistory();
      window.actionFixture.viewerReplaceOwner(accountId, true);
    }, scope.accountId);
    await ready();

    await open("image");
    await button("Next attachment").click();
    await viewer.locator("video").waitFor();
    await button("Forward message").click();
    const recipients = forward.getByRole("combobox", { name: "Recipient chat", exact: true });
    await recipients.waitFor();
    assert.equal(await viewer.count(), 0);
    assert.deepEqual(await actions("reviewMessageForward"), [{
      thread: scope, selection: { messageId: "viewer-video", rowKey: "20001",
        ownerContext: { accountId: scope.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) } }, query: "",
    }]);
    assert.deepEqual(await actions("forwardMessage"), []);
    await recipients.selectOption("gallery-recipient");
    await forward.getByRole("button", { name: "Forward message", exact: true }).click();
    await forward.getByText("Message forwarded.", { exact: true }).waitFor();
    assert.deepEqual(await actions("forwardMessage"), [{ thread: scope, context: "f".repeat(32), targetChatId: "gallery-recipient" }]);
    await forward.getByRole("button", { name: "Close", exact: true }).click();

    await open("video");
    await viewer.locator("video").waitFor();
    await button("Delete message").click();
    const remove = deletion.getByRole("button", { name: "Delete message", exact: true });
    await remove.waitFor();
    assert.equal(await viewer.count(), 0);
    assert.equal(await remove.isDisabled(), true);
    assert.deepEqual(await actions("deleteMessages"), []);
    await deletion.getByLabel("Everyone", { exact: true }).check();
    await page.evaluate(thread => window.actionFixture.viewerChatInvalidated({ ...thread, accountId: "Beta" }), scope);
    assert.equal(await remove.isEnabled(), true);
    await page.evaluate(thread => {
      // The exact chat notice and submission occur in the same callback,
      // before React can disable the old confirmation.
      window.actionFixture.viewerChatInvalidated(thread);
      document.querySelector(".message-action-dialog form").requestSubmit();
    }, scope);
    await deletion.getByText("This saved attachment changed. Open it again before taking another action.", {exact:true}).waitFor();
    assert.deepEqual(await actions("deleteMessages"), []);
    await deletion.getByRole("button", { name: "Cancel", exact: true }).click();
    await ready();
    await open("image");
    await button("Next attachment").click();
    await viewer.locator("video").waitFor();
    await button("Delete message").click();
    await deletion.getByLabel("Everyone", { exact: true }).check();
    await remove.click();
    await deletion.waitFor({ state: "hidden" });
    assert.deepEqual(await actions("deleteMessages"), [{ thread: scope, messageIds: ["viewer-video"], revoke: true }]);
    await live(0);
  } finally {
    await releaseClose();
    await page.evaluate(() => {
      window.actionFixture.releaseViewerHistory();
      window.actionFixture.galleryActions(false);
    });
    await language("en");
    await desktop();
  }
}
