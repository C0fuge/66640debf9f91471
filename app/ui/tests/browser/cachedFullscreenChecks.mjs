import assert from "node:assert/strict";
import { join } from "node:path";

export function ownsCachedFullscreen(page, expected = true) {
  return page.waitForFunction(active => {
    const stage = document.querySelector(".cached-media-viewer[open] .cached-media-stage");
    return active ? !!stage && document.fullscreenElement === stage : document.fullscreenElement === null;
  }, expected);
}

export async function checkCachedFullscreen({ page, dialog, kind, screenshotDir }) {
  const close = dialog.getByRole("button", { name: /^(Close viewer|Закрыть просмотр)$/ });
  const button = name => dialog.getByRole("button", { name, exact: true });
  const media = dialog.locator(kind === "image" ? "img" : "video");
  const source = await media.getAttribute("src");
  const original = await media.elementHandle();
  try {
    await close.focus();
    await page.keyboard.press("Control+f");
    await ownsCachedFullscreen(page, false);
    await page.keyboard.press("f");
    await ownsCachedFullscreen(page);
    await button("Exit full screen").waitFor();
    assert.equal(await close.evaluate(element => element === document.activeElement), true);
    assert.equal(await media.evaluate((element, node) => element === node, original), true);
    if (kind === "video") {
      const wasMuted = await media.evaluate(element => element.muted);
      await page.keyboard.press("m");
      assert.equal(await media.evaluate(element => element.muted), !wasMuted);
      await page.keyboard.press("m");
      assert.equal(await media.evaluate(element => element.muted), wasMuted);
      await page.keyboard.press("l");
      await page.waitForFunction(() => {
        const video = document.querySelector(".cached-media-viewer video");
        return !video.seeking && video.currentTime === Math.min(10, video.duration);
      });
      await page.keyboard.press("j");
      await page.waitForFunction(() => {
        const video = document.querySelector(".cached-media-viewer video");
        return video.currentTime === 0 && !video.seeking;
      });
      await media.evaluate(video => {
        video.dataset.fullscreenPlayed = "no";
        video.addEventListener("playing", () => { video.dataset.fullscreenPlayed = "yes"; }, { once: true });
      });
      await dialog.locator(".cached-media-stage").focus();
      await page.keyboard.press("Space");
      await page.waitForFunction(() => document.querySelector(".cached-media-viewer video")?.dataset.fullscreenPlayed === "yes");
      await page.keyboard.press("Space");
      assert.equal(await media.evaluate(video => video.paused), true);
    }
    await page.keyboard.press("Escape");
    await ownsCachedFullscreen(page, false);
    await button("Full screen").waitFor();
    assert.equal(await dialog.isVisible(), true);
    if (kind === "image") {
      await page.keyboard.press("r");
      await page.keyboard.press("Equal");
    }
    const transformed = kind === "image" ? (await media.getAttribute("style"))?.match(/rotate\([^)]+\) scale\([^)]+\)/)?.[0] : null;
    if (kind === "image") {
      const stage = dialog.locator(".cached-media-stage");
      await stage.evaluate(element => {
        element.requestFullscreen = () => Promise.reject(new TypeError("synthetic fullscreen refusal"));
      });
      await button("Full screen").click();
      await dialog.getByText("Could not enter full screen.", { exact: true }).waitFor();
      await ownsCachedFullscreen(page, false);
      assert.equal(await media.getAttribute("src"), source);
      await stage.evaluate(element => { delete element.requestFullscreen; });
    }

    for (const [locale, width, height, enter, leave] of [
      ["en", 1280, 900, "Full screen", "Exit full screen"],
      ["ru", 375, 667, "На весь экран", "Выйти из полноэкранного режима"],
    ]) {
      await page.setViewportSize({ width, height });
      await page.evaluate(locale => window.actionFixture.externalPreferences({ locale }), locale);
      const control = await button(enter).elementHandle();
      await button(enter).click();
      await ownsCachedFullscreen(page);
      const exit = button(leave);
      await exit.waitFor();
      assert.equal(await exit.evaluate((element, node) => element === node && element === document.activeElement, control), true);
      await control.dispose();
      assert.equal(await exit.evaluate(element => {
        const stage = document.fullscreenElement.getBoundingClientRect();
        const button = element.getBoundingClientRect();
        const hit = document.elementFromPoint(button.x + button.width / 2, button.y + button.height / 2);
        return stage.left === 0 && stage.top === 0 && stage.right === innerWidth && stage.bottom === innerHeight
          && button.left >= 0 && button.right <= innerWidth && button.top >= 0 && button.bottom <= innerHeight
          && (hit === element || element.contains(hit));
      }), true);
      assert.equal(await media.evaluate((element, node) => element === node, original), true);
      assert.equal(await media.getAttribute("src"), source);
      if (transformed) assert.equal((await media.getAttribute("style"))?.includes(transformed), true);
      if (screenshotDir) await page.screenshot({ path: join(screenshotDir, `cached-fullscreen-${kind}-${locale}-${width}.png`) });
      if (locale === "en") await page.evaluate(() => document.exitFullscreen());
      else await exit.click();
      await ownsCachedFullscreen(page, false);
      await button(enter).waitFor();
    }
    await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "en" }));
    await page.setViewportSize({ width: 1280, height: 900 });
    await button("Full screen").waitFor();
    assert.equal(await media.evaluate((element, node) => element === node, original), true);
    assert.equal(await media.getAttribute("src"), source);
    if (kind === "video") assert.equal(await media.evaluate(element => element.paused && element.controls && !element.autoplay), true);
  } finally { await original.dispose(); }
}

// Simulate only the browser's fullscreen stack and deferred settlement; the
// original App viewer still navigates to a different decoded attachment.
export async function checkStaleFullscreenSettlement({ page, dialog, open, close }) {
  for (const result of ["fulfilled", "rejected"]) {
    await open("image");
    await dialog.locator("img").waitFor();
    const stage = dialog.locator(".cached-media-stage");
    try {
      await stage.evaluate(element => {
        let active = null, resolve, reject;
        const exits = [];
        const changed = () => document.dispatchEvent(new Event("fullscreenchange"));
        Object.defineProperties(document, {
          fullscreenElement: { configurable: true, get: () => active },
          exitFullscreen: { configurable: true, value: async () => {
            exits.push(active === element ? "stage" : "native");
            active = null;
            changed();
          } },
        });
        element.requestFullscreen = () => new Promise((accept, refuse) => {
          resolve = accept;
          reject = refuse;
          active = element;
          changed();
        });
        window.fullscreenSettlement = {
          settle(result) {
            active = element.querySelector("video");
            if (!active) throw Error("No replacement video");
            changed();
            if (result === "fulfilled") resolve();
            else reject(new TypeError("synthetic stale entry rejection"));
          },
          covered() { return { native: active?.localName, exits: [...exits] }; },
          resurface() {
            active = element;
            changed();
            return { active: active?.localName ?? null, exits: [...exits] };
          },
          restore() {
            delete element.requestFullscreen;
            delete document.fullscreenElement;
            delete document.exitFullscreen;
            delete window.fullscreenSettlement;
            changed();
          },
        };
      });
      await dialog.getByRole("button", { name: "Full screen", exact: true }).click();
      const exiting = dialog.getByRole("button", { name: "Exit full screen", exact: true });
      await exiting.waitFor();
      assert.equal(await exiting.getAttribute("aria-disabled"), "true");
      await dialog.getByRole("button", { name: "Next attachment", exact: true }).click();
      await dialog.locator("video").waitFor();
      const source = await dialog.locator("video").getAttribute("src");
      await page.evaluate(value => window.fullscreenSettlement.settle(value), result);
      assert.deepEqual(await page.evaluate(() => window.fullscreenSettlement.covered()), { native: "video", exits: [] });
      assert.deepEqual(await page.evaluate(() => window.fullscreenSettlement.resurface()), { active: null, exits: ["stage"] }, result);
      assert.equal(await dialog.locator("video").getAttribute("src"), source);
    } finally {
      await page.evaluate(() => window.fullscreenSettlement?.restore());
      await close();
    }
  }
}
