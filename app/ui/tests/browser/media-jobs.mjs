import { pressThreadAction } from "./threadActions.mjs";
// Remote Chromium only. Real App/ThreadPane; all accounts, jobs and copies are synthetic.
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { createServer } from "vite";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53178, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.name + ": " + error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript", body: 'import "/tests/browser/mediaJobsFixture.tsx";' }));
  await page.goto(server.resolvedUrls.local[0]);
  const choose = async account => {
    await page.getByRole("button", { name: `${account}, Fixture, connected`, exact: true }).click();
    await page.getByRole("button").filter({ hasText: `${account} attachments` }).click();
    await page.getByRole("heading", { name: `${account} attachments`, exact: true }).waitFor();
    await page.getByText(`${account} download caption`, { exact: true }).waitFor();
  };
  const bubble = account => page.getByRole("article").filter({ hasText: `${account} download caption` });
  const panel = () => page.getByRole("dialog");
  const close = () => panel().getByRole("button", { name: "Close panel", exact: true }).click();
  const starts = () => page.evaluate(() => window.mediaJobsFixture.requests().filter(request => request.method.startsWith("startMedia")));
  const openAttachment = async account => {
    const reveal = bubble(account).getByRole("button", { name: "Reveal attachment details", exact: true });
    if (await reveal.count()) await reveal.click();
    await bubble(account).getByRole("button", { name: "Attachment actions", exact: true }).click();
    await panel().getByRole("button", { name: "Latest jobs", exact: true }).waitFor();
    await page.waitForFunction(() => [...document.querySelectorAll("dialog button")].some(button => button.textContent === "Latest jobs" && !button.disabled));
  };
  const capture = async name => {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await page.evaluate(async () => {
      await document.fonts.ready;
      let previous = "", stable = 0, snapshot;
      const deadline = performance.now() + 5000;
      while (performance.now() < deadline) {
        await new Promise(resolve => requestAnimationFrame(resolve));
        snapshot = [...document.querySelectorAll(".thread-row[data-index]")].sort((a,b) => Number(a.dataset.index) - Number(b.dataset.index))
          .map(row => { const bounds = row.getBoundingClientRect(); return [bounds.top, bounds.bottom]; });
        const valid = snapshot.length === 4 && snapshot.every(([top,bottom], i) => bottom > top && (!i || top >= snapshot[i-1][1] - 0.5));
        const next = JSON.stringify(snapshot);
        stable = valid ? (next === previous ? stable + 1 : 1) : 0; previous = next;
        if (stable >= 3) return;
      }
      throw Error("Attachment action rows did not settle without overlap: " + JSON.stringify(snapshot));
    });
    await panel().evaluate(element => { element.scrollTop = 0; });
    const directory = resolve(process.env.CH_SCREENSHOT_DIR);
    await mkdir(directory, { recursive: true });
    await page.screenshot({ path: join(directory, name), fullPage: true });
  };
  await choose("Alpha");
  assert.equal(await bubble("Alpha").getByRole("button", { name: "Attachment actions", exact: true }).count(), 0, "spoiler actions are withheld before reveal");
  assert.equal(await page.getByRole("article").filter({ hasText: "Pending attachment" }).getByRole("button").count(), 0);
  assert.deepEqual(await starts(), [], "mounting and reading history never starts a download");
  await openAttachment("Alpha");
  await panel().getByText("No jobs in this page.", { exact: true }).waitFor({ state: "hidden" });
  await panel().getByRole("button", { name: "Earlier jobs", exact: true }).waitFor();
  assert.equal(await panel().getByRole("button", { name: "Save a new copy", exact: true }).count(), 0, "browser provider false hides Save");
  assert.equal((await starts()).length, 0);
  await panel().getByRole("button", { name: "Download attachment", exact: true }).click();
  await page.waitForFunction(() => window.mediaJobsFixture.requests().some(request => request.method === "startMediaDownload"));
  const original = (await starts())[0].params;
  assert.deepEqual(original.thread, { accountId: "Alpha", chatId: "same-chat", topicId: "42" });
  assert.equal(original.sessionId, "fixture-session"); assert.match(original.requestKey, /^[A-Za-z0-9_-]{1,64}$/);
  assert.deepEqual(Object.keys(original).sort(), ["messageId", "requestKey", "sessionId", "thread"]);
  await close();
  await choose("Beta");
  await page.evaluate(() => window.mediaJobsFixture.loseFirst());
  await openAttachment("Beta");
  await panel().getByText("No jobs in this page.", { exact: true }).waitFor();
  assert.equal(await panel().locator("[data-job-id^=Alpha]").count(), 0, "same IDs in another account do not acquire late results");
  assert.equal((await starts()).length, 1);
  await close();
  await choose("Alpha");
  await openAttachment("Alpha");
  await panel().getByRole("button", { name: "Recover request", exact: true }).click();
  await panel().getByText(/No receipt has appeared/).waitFor();
  assert.equal(await panel().getByRole("button", { name: "Download attachment", exact: true }).isDisabled(), true);
  await page.evaluate(() => window.mediaJobsFixture.admitFirst());
  await panel().getByRole("button", { name: "Recover request", exact: true }).click();
  await panel().getByText("Recovered the existing job. No operation was restarted.", { exact: true }).waitFor();
  await panel().locator("[data-job-id=Alpha-new-1]").getByText("Downloading", { exact: true }).waitFor();
  assert.equal((await starts()).length, 1, "same-key recovery never submits another start");
  await capture("attachment-jobs-download.png");
  await page.evaluate(() => { window.mediaJobsFixture.finishDownload(); window.mediaJobsFixture.provider(true); });
  await panel().getByRole("button", { name: "Save a new copy", exact: true }).waitFor();
  await panel().getByRole("button", { name: "Save a new copy", exact: true }).click();
  const saving = panel().locator("[data-job-id=Alpha-new-2]");
  await saving.getByText("Choosing destination", { exact: true }).waitFor();
  assert.match(await panel().textContent(), /existing files will not be replaced/);
  await saving.getByRole("button", { name: "Cancel job", exact: true }).click();
  await saving.getByText("Cancellation requested; waiting for completion", { exact: true }).waitFor();
  assert.equal(await panel().getByRole("button", { name: "Save a new copy", exact: true }).isDisabled(), true);
  await capture("attachment-jobs-cancelling.png");
  await page.evaluate(() => window.mediaJobsFixture.settleChooser());
  await saving.getByText("Cancelled", { exact: true }).waitFor();
  assert.equal(await page.evaluate(() => window.mediaJobsFixture.copies()), 0, "late chooser completion after cancellation cannot become a copy");
  await page.evaluate(() => window.mediaJobsFixture.offline());
  await panel().getByRole("button", { name: "Save a new copy", exact: true }).click();
  await panel().locator("[data-job-id=Alpha-new-3]").getByText("Choosing destination", { exact: true }).waitFor();
  assert.equal(await panel().getByRole("button", { name: "Download attachment", exact: true }).isDisabled(), true);
  await page.evaluate(() => window.mediaJobsFixture.settleChooser());
  await panel().locator("[data-job-id=Alpha-new-3]").getByText("Saved a new copy", { exact: true }).waitFor();
  assert.equal(await page.evaluate(() => window.mediaJobsFixture.copies()), 1);
  await capture("attachment-jobs-save-copy.png");
  const writes = await starts();
  assert.equal(writes.length, 3); assert.notEqual(writes[1].params.requestKey, writes[2].params.requestKey);
  // A scoped descriptor change keeps the panel open but revokes new starts.
  await page.evaluate(() => window.mediaJobsFixture.deleteTarget());
  await panel().getByText(/The attachment changed/).waitFor();
  assert.equal(await panel().getByRole("button", { name: "Download attachment", exact: true }).isDisabled(), true);
  assert.equal(await panel().getByRole("button", { name: "Save a new copy", exact: true }).isDisabled(), true);
  assert.equal(await panel().getByText("Alpha download caption", { exact: true }).count(), 0, "changed attachment captions are withheld");
  assert.deepEqual(await starts(), writes, "descriptor invalidation never restarts an operation");
  // A hard reset can lose a history-clear event, so it discards the selection
  // entirely. Fresh synthetic history must not reopen that old descriptor.
  await page.evaluate(() => window.mediaJobsFixture.reset());
  await panel().waitFor({ state: "detached" });
  await page.getByText("Last caption", { exact: true }).waitFor();
  assert.equal(await panel().count(), 0, "reset disposes the selected attachment panel");
  assert.equal(await page.getByText("Alpha download caption", { exact: true }).count(), 0, "fresh history does not restore the deleted attachment row");
  assert.deepEqual(await starts(), writes, "reset never automatically downloads or saves the discarded attachment");
  assert.equal(await page.evaluate(() => window.mediaJobsFixture.copies()), 1);
  await pressThreadAction(page, "Attachment jobs");
  await panel().getByLabel("Job scope").selectOption({ label: "Topic 42" });
  await panel().getByRole("button", { name: "Earlier jobs", exact: true }).click();
  const deletedJob = panel().locator("[data-job-id=Alpha-old-1]");
  await deletedJob.getByRole("button", { name: "Cancel job", exact: true }).click();
  await deletedJob.getByText("Cancelled", { exact: true }).waitFor();
  assert.equal((await starts()).length, 3, "delete/reset, paging and recovery do not replay jobs");
  await close();
  const left = await page.locator(".thread-bubble").evaluateAll(rows => rows.map(row => Math.round(row.getBoundingClientRect().left)));
  assert.equal(new Set(left).size, 1, "incoming and outgoing bubbles stay left aligned");
  assert.equal(await page.locator("a[href^='file:'], img, iframe").count(), 0);

  await page.goto(new URL("?album=1", server.resolvedUrls.local[0]).href);
  await page.getByRole("button", { name: "Alpha, Fixture, connected", exact: true }).click();
  await page.getByRole("button").filter({ hasText: "Alpha attachments" }).click();
  const album = page.getByRole("list", { name: "Album attachments" });
  const photo = album.getByRole("listitem", { name: "Attachment 1" });
  const video = album.getByRole("listitem", { name: "Attachment 2" });
  const mixed = page.getByRole("article").filter({ hasText: "Mixed album caption" });
  await mixed.getByText("3 attachments", { exact: true }).waitFor();
  assert.equal(await mixed.getByRole("button", { name: "Attachment actions" }).count(), 0);
  await photo.getByText("Album photo.png").waitFor();
  assert.equal(await video.getByRole("button", { name: "Attachment actions" }).count(), 0);
  assert.equal(await video.getByRole("button", { name: "Open saved media" }).count(), 0);
  assert.equal(await video.getByText("Album video.mp4").count(), 0);
  assert.equal(await album.locator("a, img, video").count(), 0);
  assert.deepEqual(await starts(), []);
  await photo.getByRole("button", { name: "Attachment actions" }).click();
  await panel().getByRole("button", { name: "Download attachment" }).click();
  await panel().getByText("Downloading", { exact: true }).waitFor();
  await close();
  await video.getByRole("button", { name: "Reveal attachment details" }).click();
  await video.getByText("Album video.mp4").waitFor();
  assert.equal(await video.locator(".thread-attachment:focus").count(), 1);
  if (process.env.CH_SCREENSHOT_DIR) await album.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, "max-album-attachments.png") });
  await video.getByRole("button", { name: "Attachment actions" }).click();
  await panel().getByText("No jobs in this page.", { exact: true }).waitFor();
  await panel().getByRole("button", { name: "Download attachment" }).click();
  await panel().getByText("Downloading", { exact: true }).waitFor();
  const downloadRequests = (await starts()).map(({ params }) => [params.thread, params.messageId, params.attachmentId]);
  const originalThread = { accountId: "Alpha", chatId: "same-chat", topicId: "42" };
  assert.deepEqual(downloadRequests, [[originalThread, "album", "photo:14"], [originalThread, "album", "video:14"]]);
  await page.evaluate(() => window.mediaJobsFixture.finishAlbumDownload("video:14"));
  await panel().getByText("Download completed", { exact: true }).waitFor();
  await panel().getByRole("button", { name: "Save a new copy", exact: true }).click();
  await panel().getByText("Choosing destination", { exact: true }).waitFor();
  const [saved] = (await starts()).filter(request => request.method === "startMediaSave");
  assert.deepEqual([saved.params.thread, saved.params.messageId, saved.params.attachmentId], [originalThread, "album", "video:14"]);
  await page.evaluate(() => window.mediaJobsFixture.editAlbum());
  await panel().getByText(/The attachment changed/).waitFor();
  assert.equal(await panel().getByRole("button", { name: "Download attachment" }).isDisabled(), true);
  await close();
  await video.getByRole("button", { name: "Reveal attachment details" }).waitFor();
  assert.equal(await video.getByText("Edited video.mp4").count(), 0);
  const previewRequests = () => page.evaluate(() => window.mediaJobsFixture.requests().filter(request => request.method.endsWith("CachedMedia")));
  assert.deepEqual(await previewRequests(), []);
  await page.evaluate(() => window.mediaJobsFixture.finishAlbumDownload("photo:14"));
  await photo.getByRole("button", { name: "Open saved media" }).click();
  await panel().getByRole("heading", { name: "Saved attachment" }).waitFor();
  const preview = panel().getByRole("img", { name: "Saved image" });
  await preview.waitFor();
  assert.equal(await preview.evaluate(async image => { await image.decode(); return image.naturalWidth; }), 1);
  await panel().getByRole("button", { name: "Close viewer" }).click();
  assert.deepEqual(await previewRequests(), [
    { method: "openCachedMedia", params: { thread: { ...originalThread, topicId: null }, attachmentId: "photo:14",
      selection: { messageId: "album", rowKey: "5", ownerContext: { accountId: "Alpha", sessionId: "a".repeat(32), contextToken: "b".repeat(32) } } } },
    { method: "closeCachedMedia", params: { sessionId: "c".repeat(32) } },
  ]);
  assert.equal(await page.locator("a[href^='file:'], img, video, iframe").count(), 0);
  assert.equal((await starts()).length, 3);

  const viewerRequests = () => page.evaluate(() => window.mediaJobsFixture.requests());
  const viewerPhoto = () => page.getByRole("listitem", { name: "Attachment 1" })
    .getByRole("button", { name: "Open saved media", exact: true });
  const downloadAndOpen = () => panel().getByRole("button", { name: "Download and open", exact: true });
  const closeViewer = () => panel().getByRole("button", { name: "Close viewer", exact: true }).click();
  async function openAlbumFixture(query = "?album=1") {
    await page.goto(new URL(query, server.resolvedUrls.local[0]).href);
    await page.getByRole("button", { name: "Alpha, Fixture, connected", exact: true }).click();
    await page.getByRole("button").filter({ hasText: "Alpha attachments" }).click();
  }
  async function startViewerDownload(older = false) {
    await openAlbumFixture(older ? "?album=1&older=1" : undefined);
    if (older) {
      await page.getByText("Mixed album caption", { exact: true }).waitFor();
      assert.equal(await viewerPhoto().count(), 0, "the older target is outside the latest History window");
      await pressThreadAction(page, "Shared media");
      await panel().getByRole("button", { name: "Search media", exact: true }).click();
      await panel().getByRole("button", { name: "Open saved message", exact: true }).click();
      await page.getByRole("button", { name: "Back to latest saved messages", exact: true }).waitFor();
    }
    const before = (await viewerRequests()).length;
    await viewerPhoto().click();
    await panel().getByText("This attachment is not saved here.", { exact: true }).waitFor();
    assert.deepEqual((await viewerRequests()).slice(before).map(request => request.method), ["openCachedMedia"],
      "opening an uncached attachment does not read jobs or start a download");
    await downloadAndOpen().click();
    await panel().getByText("Downloading", { exact: true }).waitFor();
    assert.equal(await panel().getByRole("progressbar", { name: "Download progress" }).getAttribute("value"), "428");
    await page.waitForFunction(() => window.mediaJobsFixture.requests()
      .some(request => request.method === "listMediaJobs" && request.params.requestKey !== null));
    const [start] = await starts();
    assert.deepEqual([start.params.thread, start.params.messageId, start.params.attachmentId], [originalThread, "album", "photo:14"]);
    assert.equal(start.params.sessionId, "fixture-session");
    return start.params.requestKey;
  }

  const requestKey = await startViewerDownload();
  if (process.env.CH_SCREENSHOT_DIR) await panel().screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, "cached-viewer-download.png") });
  await page.evaluate(() => window.mediaJobsFixture.finishAlbumDownload("photo:14"));
  await panel().getByRole("img", { name: "Saved image" }).waitFor();
  const completed = await viewerRequests();
  assert.deepEqual(completed.map(request => request.method),
    ["openCachedMedia", "listMediaJobs", "startMediaDownload", "listMediaJobs", "listMediaJobs", "openCachedMedia"]);
  assert.deepEqual(completed.filter(request => request.method === "listMediaJobs").map(request => request.params),
    [null, requestKey, requestKey].map(key => ({ thread: originalThread, cursor: null, requestKey: key })));
  const reopened = completed.at(-1).params;
  assert.deepEqual(reopened, { ...completed[0].params, galleryFingerprint: reopened.galleryFingerprint });
  assert.equal(JSON.parse(reopened.galleryFingerprint).at(-1), "photo:14");
  await closeViewer();

  await startViewerDownload();
  await page.evaluate(() => window.mediaJobsFixture.finishAlbumDownload("photo:14", "wrongJob"));
  await panel().getByText("The download outcome is unknown. Check Attachment jobs.", { exact: true }).waitFor();
  assert.equal((await previewRequests()).length, 1, "an alternate job cannot authorize opening even when bytes are present");
  assert.equal((await starts()).length, 1);
  await closeViewer();

  await startViewerDownload();
  await page.evaluate(() => window.mediaJobsFixture.finishAlbumDownload("photo:14", "wrongGeneration"));
  await panel().getByText("This saved attachment changed or the viewer is busy. Close and open it again.", { exact: true }).waitFor();
  assert.deepEqual((await previewRequests()).map(request => request.method), ["openCachedMedia", "openCachedMedia", "closeCachedMedia"]);
  assert.equal(await page.evaluate(() => window.mediaJobsFixture.previewSources()), 0,
    "a different native History generation closes before requesting source bytes");
  await closeViewer();

  await startViewerDownload(true);
  const historyReads = (await viewerRequests()).filter(request => request.method === "history").length;
  await page.evaluate(() => {
    window.mediaJobsFixture.holdWindowProof();
    window.mediaJobsFixture.finishAlbumDownload("photo:14");
  });
  await page.waitForFunction(() => window.mediaJobsFixture.windowProofWaiting());
  assert.equal((await previewRequests()).length, 1, "the viewer waits for a verified window before reopening");
  await page.evaluate(() => window.mediaJobsFixture.releaseWindowProof());
  await panel().getByRole("img", { name: "Saved image" }).waitFor();
  const olderRequests = await viewerRequests();
  const exactWindow = { thread: { ...originalThread, topicId: null }, messageId: "album", limit: 50 };
  assert.deepEqual(olderRequests.filter(request => request.method === "openCachedMessage").map(request => request.params), [
    { ...exactWindow, context: "fixture-shared" }, exactWindow, exactWindow,
  ]);
  assert.equal(olderRequests.filter(request => request.method === "history").length, historyReads,
    "download completion does not replace the exact window with latest History");
  await panel().getByRole("button", { name: "Next attachment", exact: true }).click();
  await panel().getByText("Older neighbor.png", { exact: true }).waitFor();
  await downloadAndOpen().click();
  await panel().getByText("Downloading", { exact: true }).waitFor();
  const neighborStart = (await starts()).at(-1).params;
  assert.deepEqual([neighborStart.thread, neighborStart.messageId, neighborStart.attachmentId], [originalThread, "album", "photo:15"]);
  await page.evaluate(() => window.mediaJobsFixture.finishAlbumDownload("photo:15"));
  await panel().getByRole("img", { name: "Saved image" }).waitFor();
  assert.equal(JSON.parse((await previewRequests()).at(-1).params.galleryFingerprint).at(-1), "photo:15");
  await closeViewer();
  await page.getByRole("button", { name: "Back to latest saved messages", exact: true }).waitFor();
  assert.equal(await viewerPhoto().count(), 1);

  await startViewerDownload(true);
  await page.evaluate(() => window.mediaJobsFixture.editOlderCaption());
  await closeViewer();
  await page.getByText("Updated older caption", { exact: true }).waitFor();
  const recoveredWindow = (await viewerRequests()).filter(request => request.method === "openCachedMessage");
  assert.deepEqual(recoveredWindow.map(request => request.params), [{ ...exactWindow, context: "fixture-shared" }, exactWindow],
    "closing a pending viewer replays the deferred refresh without another account event");
  assert.equal((await previewRequests()).length, 1, "recovering history cannot reopen the attachment");

  await startViewerDownload();
  await page.evaluate(() => {
    window.mediaJobsFixture.signOutStarted();
    window.mediaJobsFixture.finishAlbumDownload("photo:14");
  });
  await panel().getByText("The cached viewer is no longer available. Close it and open the attachment again.", { exact: true }).waitFor();
  assert.equal((await previewRequests()).length, 1, "an admitted sign-out prevents reopening even with the matching completion");
  await closeViewer();

  await openAlbumFixture("?album=1&oversized=1");
  await viewerPhoto().click();
  await panel().getByText("This attachment is not saved here. Download it explicitly first, then open it again.", { exact: true }).waitFor();
  assert.equal(await downloadAndOpen().count(), 0, "the combined action respects the viewer size limit");
  await closeViewer();
  await page.getByRole("listitem", { name: "Attachment 1" }).getByRole("button", { name: "Attachment actions", exact: true }).click();
  const manualDownload = panel().getByRole("button", { name: "Download attachment", exact: true });
  await page.waitForFunction(() => [...document.querySelectorAll("dialog button")]
    .some(button => button.textContent === "Download attachment" && !button.disabled));
  assert.equal(await manualDownload.isEnabled(), true, "the separate job can still download an oversized viewer attachment");
  assert.deepEqual(await starts(), []);
  await close();

  await startViewerDownload();
  await page.evaluate(() => window.mediaJobsFixture.finishAlbumDownload("photo:14", "held"));
  await page.waitForFunction(() => window.mediaJobsFixture.proofWaiting());
  await closeViewer();
  await page.getByRole("button", { name: "Beta, Fixture, connected", exact: true }).click();
  await page.getByRole("button").filter({ hasText: "Beta attachments" }).click();
  await viewerPhoto().click();
  await downloadAndOpen().waitFor();
  await page.evaluate(async () => {
    window.mediaJobsFixture.releaseProof();
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
  assert.deepEqual((await previewRequests()).map(request => [request.method, request.params.thread?.accountId]),
    [["openCachedMedia", "Alpha"], ["openCachedMedia", "Beta"]], "a late confirmation cannot issue an open in either account");
  assert.equal((await starts()).length, 1);
  assert.equal(await panel().getByRole("img", { name: "Saved image" }).count(), 0);
  await closeViewer();

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(new URL("?inline=1", server.resolvedUrls.local[0]).href);
  const openInlineChat = async account => {
    const back = page.getByRole("button", { name: "Chats", exact: true });
    if (await back.isVisible()) await back.click();
    await choose(account);
  };
  await openInlineChat("Alpha");
  const alpha = bubble("Alpha");
  const cancel = alpha.getByRole("button", {name: "Cancel job", exact: true});
  const progress = alpha.getByRole("progressbar", {name: "Download progress", exact: true});
  const download = alpha.getByRole("button", {name: "Download attachment", exact: true});
  const retry = alpha.getByRole("button", {name: "Retry", exact: true});
  assert.equal(await download.count(), 0, "the spoiler also hides inline download");
  await alpha.getByRole("button", { name: "Reveal attachment details" }).click();
  await download.click();
  await cancel.waitFor();
  await page.waitForFunction(() => document.querySelector(".thread-inline-progress")?.getAttribute("aria-valuenow") === "428");
  assert.equal(await panel().count(), 0, "the explicit circle starts without a dialog");
  assert.equal(await progress.getAttribute("aria-valuenow"), "428");
  if (process.env.CH_SCREENSHOT_DIR) {
    await alpha.screenshot({path:join(process.env.CH_SCREENSHOT_DIR, "inline-download-390.png")});
  }
  await openInlineChat("Beta");
  assert.equal(await bubble("Beta").getByRole("progressbar").count(), 0, "another account with the same IDs has no inline job");
  await openInlineChat("Alpha");
  await alpha.getByRole("button", { name: "Reveal attachment details" }).click();
  await cancel.click();
  await retry.waitFor();
  const inlineRequests = await viewerRequests();
  assert.deepEqual(inlineRequests.filter(item => item.method === "cancelMediaJob").map(item => item.params),
    [{thread:originalThread, sessionId:"fixture-session", jobId:"Alpha-new-1"}]);
  await retry.click();
  await cancel.waitFor();
  await page.evaluate(() => window.mediaJobsFixture.inlineDownload("running"));
  await page.waitForFunction(() => document.querySelector(".thread-inline-progress")?.getAttribute("aria-valuenow") === "714");
  await page.evaluate(() => window.mediaJobsFixture.inlineDownload("failed"));
  await retry.waitFor();
  await retry.click();
  await cancel.waitFor();
  await page.evaluate(() => window.mediaJobsFixture.inlineDownload("succeeded"));
  await alpha.getByRole("button", {name: "Download completed", exact: true}).waitFor();
  assert.equal(await starts().then(items => items.length), 3, "only explicit starts and retries dispatch");
  assert.deepEqual(errors, []);
  console.log("Explicit attachment jobs, scoped recovery, late cancellation, album actions and viewer download passed Chromium checks.");
} finally { await browser?.close(); await server.close(); }
