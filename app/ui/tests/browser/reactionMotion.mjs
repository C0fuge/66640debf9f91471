import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 0, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ reducedMotion: "no-preference" });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.addInitScript(() => {
    const original = CanvasRenderingContext2D.prototype.clearRect;
    window.effectDraws = 0;
    CanvasRenderingContext2D.prototype.clearRect = function (...args) {
      if (this.canvas.closest(".reaction-effect")) window.effectDraws++;
      return original.apply(this, args);
    };
  });
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript",
    body: 'import "/tests/browser/reactionMotionFixture.tsx";' }));
  await page.goto(server.resolvedUrls.local[0]);
  const selector = '.reaction-effect canvas:not([hidden])';
  const duration = async value => {
    await page.evaluate(value => window.reactionMotionFixture.duration(value), value);
    await page.waitForFunction(value => document.documentElement.style.getPropertyValue("--app-motion-duration") === `${value}ms`, value);
  };
  const visibleDot = x => page.waitForFunction(({ selector, x }) =>
    document.querySelector(selector)?.getContext("2d").getImageData(x, 16, 1, 1).data[3] === 255, { selector, x });
  const open = () => page.getByRole("button", { name: "Open effect", exact: true }).click();
  const close = () => page.getByRole("button", { name: "Close effect", exact: true }).click();
  const drawCount = () => page.evaluate(() => window.effectDraws);
  async function stopsDrawing(message) {
    const count = await drawCount();
    await page.evaluate(async () => {
      for (let frame = 0; frame < 5; frame++) await new Promise(requestAnimationFrame);
    });
    assert.equal(await drawCount(), count, message);
  }

  await duration(0);
  await open();
  await visibleDot(14);
  await stopsDrawing("0 ms preserves a still preview without scheduling more draws");

  await duration(150);
  await visibleDot(114);
  // The right edge reaches this pixel just before the last frame.
  await visibleDot(124);
  await page.evaluate(async () => {
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  });
  await stopsDrawing("one-shot effects with a nonzero in-point stop at the last frame");

  await page.emulateMedia({ reducedMotion: "reduce" });
  await visibleDot(14);
  await stopsDrawing("enabling OS reduced motion restores the still preview");
  await close();
  await stopsDrawing("closing the effect stops drawing");
  await open();
  await visibleDot(14);
  await stopsDrawing("an effect opened with OS reduced motion is still");
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await visibleDot(114);
  await duration(0);
  await visibleDot(14);
  await stopsDrawing("turning app animation off again restores the still preview");
  await close();
  assert.deepEqual(await page.evaluate(() => window.reactionMotionFixture.sessions()), { opened: 4, closed: 4 });
  assert.deepEqual(errors, []);
  console.log("reaction motion: finished once, preference changes, static previews and media cleanup passed");
} finally {
  await browser?.close();
  await server.close();
}
