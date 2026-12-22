import { chooseAccountAction, accountActionToggle, openAccountActions } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkSavedGifs({page, screenshotDir}) {
  const panel = page.getByRole("dialog", {name:/^(Saved GIFs|Сохранённые GIF)$/});
  const button = name => panel.getByRole("button", {name, exact:true});
  const media = panel.locator("img,video");
  const thumbnail = button("Open GIF thumbnail"), video = button("Open GIF video");
  const list = button("Load saved GIFs"), refresh = button("Refresh saved GIFs");
  const state = () => page.evaluate(() => window.actionFixture.savedGifs.state());
  const hold = mode => page.evaluate(value => window.actionFixture.savedGifs.hold(value), mode);
  const release = () => page.evaluate(() => window.actionFixture.savedGifs.release());
  const nextList = mode => page.evaluate(value => window.actionFixture.savedGifs.nextList(value), mode);
  const prefs = await page.evaluate(() => structuredClone(window.actionFixture.preferences().preferences));
  const viewport = page.viewportSize();
  const close = async () => {
    await button(/^(Close dialog|Закрыть диалог)$/).click();
    await panel.waitFor({state:"detached"});
  };
  const switchAccount = name => page.getByRole("button", {name:`${name}, Fixture, connected`, exact:true}).click();

  await page.evaluate(() => window.actionFixture.externalPreferences({locale:"en"}));
  await page.setViewportSize({width:1280, height:900});
  const actions = await openAccountActions(page);
  assert.equal(await actions.getByRole("button", {name:"Saved GIFs", exact:true}).count(), 0);
  await accountActionToggle(page).click();
  await page.evaluate(() => window.actionFixture.savedGifs.enable(true));
  await switchAccount("Alpha");
  try {
    const initial = await state();
    await chooseAccountAction(page, "Saved GIFs");
    await list.waitFor();
    assert.deepEqual(await state(), initial, "opening the panel does no GIF IO");
    await nextList("empty");
    await list.click();
    await panel.getByText("No supported saved GIFs to display.", {exact:true}).waitFor();
    await nextList("full");
    await refresh.click();
    await panel.getByText("Showing 100 saved GIFs. There may be more.", {exact:true}).waitFor();
    assert.equal(await panel.getByRole("listitem").count(), 100);
    await refresh.click();
    await panel.getByRole("listitem").nth(1).waitFor({state:"detached"});
    await panel.getByText("32 × 24 · 1 s", {exact:true}).waitFor();
    assert.equal(await media.count(), 0);
    const observed = await state();
    assert.deepEqual(observed.calls, Array.from({length:3}, () => ({method:"listSavedGifs", params:{accountId:"Alpha"}})));

    await hold("source");
    await thumbnail.click();
    await page.waitForFunction(count => window.actionFixture.savedGifs.state().sourceCalls === count + 1, observed.sourceCalls);
    await panel.getByText("Opening saved GIF…", {exact:true}).waitFor();
    assert.equal(await media.count(), 0);
    assert.equal(await video.isDisabled(), true);
    const thumbnailSession = (await state()).live[0];
    await release();
    const image = panel.getByRole("img", {name:"Saved GIF preview"});
    await image.waitFor();
    await page.waitForFunction(() => {
      const image = document.querySelector(".sticker-static-preview img");
      return image?.complete && image.naturalWidth === 32 && image.naturalHeight === 24;
    });
    const thumbnailCall = (await state()).calls.at(-1);
    assert.equal(thumbnailCall.method, "openSavedGif");
    assert.deepEqual(Object.keys(thumbnailCall.params).sort(), ["accountId", "context", "gifId", "mode"]);
    assert.equal(thumbnailCall.params.accountId, "Alpha");
    assert.equal(thumbnailCall.params.mode, "thumbnail");
    const panelText = await panel.textContent();
    assert.equal(panelText.includes(thumbnailCall.params.gifId) || panelText.includes(thumbnailCall.params.context), false);
    await button("Close preview").click();
    await image.waitFor({state:"detached"});
    assert.equal(await thumbnail.evaluate(target => target === document.activeElement), true);
    assert.deepEqual((await state()).closes, [thumbnailSession]);

    await video.click();
    const player = panel.locator("video");
    await player.waitFor();
    await page.waitForFunction(() => {
      const video = document.querySelector(".sticker-static-preview video");
      return video?.readyState >= 1 && video.videoWidth === 32 && video.videoHeight === 24 && video.duration === 1;
    });
    assert.equal(await player.evaluate(element => element.controls && element.loop && element.paused && !element.autoplay), true);
    const clip = await state();
    assert.deepEqual(clip.calls.at(-1), {method:"openSavedGif", params:{...thumbnailCall.params, mode:"clip"}});
    if (screenshotDir) await page.screenshot({path:join(screenshotDir, "saved-gif-video-en-desktop.png")});
    await refresh.click();
    await video.waitFor();
    assert.equal(await media.count(), 0);
    assert.deepEqual((await state()).closes, [thumbnailSession, clip.live[0]]);

    await hold("descriptor");
    await video.click();
    await panel.getByText("Opening saved GIF…", {exact:true}).waitFor();
    await page.waitForFunction(() => window.actionFixture.savedGifs.state().live.length === 1);
    const held = await state();
    await close();
    await switchAccount("Beta");
    await switchAccount("Alpha");
    await chooseAccountAction(page, "Saved GIFs");
    assert.deepEqual(await state(), held, "account changes and reopening perform no GIF IO");
    await list.click();
    await video.waitFor();
    assert.equal(await video.isDisabled(), true);
    await release();
    await video.click({trial:true});
    assert.equal(await media.count(), 0);
    const stale = await state();
    assert.equal(stale.sourceCalls, held.sourceCalls);
    assert.deepEqual(stale.closes, [...held.closes, held.live[0]]);
    assert.equal(stale.live.length, 0);

    await hold("source");
    await video.click();
    await page.waitForFunction(count => window.actionFixture.savedGifs.state().sourceCalls === count + 1, stale.sourceCalls);
    const materializing = await state();
    await refresh.click();
    await video.waitFor();
    assert.equal(await video.isDisabled(), true);
    assert.deepEqual((await state()).closes, [...materializing.closes, materializing.live[0]]);
    await release();
    await video.click({trial:true});
    assert.equal(await media.count(), 0);
    const refreshed = await state();
    assert.equal(refreshed.disposed, materializing.disposed + 1);
    assert.equal(refreshed.live.length, 0);

    await page.evaluate(() => window.actionFixture.externalPreferences({locale:"ru"}));
    await page.setViewportSize({width:375, height:667});
    for (const label of ["Обновить список GIF", "Открыть миниатюру GIF", "Открыть видео GIF"]) {
      const control = button(label);
      await control.scrollIntoViewIfNeeded();
      const geometry = await control.evaluate(element => {
        element.scrollIntoView({block:"center", inline:"nearest", behavior:"instant"});
        const box = element.getBoundingClientRect();
        const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return {label:element.textContent, box:box.toJSON(), viewport:[innerWidth, innerHeight],
          reachable:box.width >= 44 && box.height >= 32 && box.left >= 0 && box.right <= innerWidth
            && box.top >= 0 && box.bottom <= innerHeight && (hit === element || element.contains(hit))};
      });
      assert.equal(geometry.reachable, true, JSON.stringify(geometry));
    }
    assert.equal(await panel.evaluate(dialog => dialog.scrollWidth <= dialog.clientWidth + 1), true);
    if (screenshotDir) await page.screenshot({path:join(screenshotDir, "saved-gifs-list-ru-375.png")});
    assert.deepEqual(await state(), refreshed, "locale and viewport changes do no GIF IO");
    await close();
    const done = await state();
    assert.equal(done.attachedCloses, 0);
    assert.equal(done.disposed, 3);
  } finally {
    await release();
    await page.evaluate(preferences => {
      window.actionFixture.savedGifs.enable(false);
      window.actionFixture.externalPreferences(preferences);
    }, prefs);
    if (viewport) await page.setViewportSize(viewport);
  }
}
