import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkCachedImageControls({ page, dialog, screenshotDir }) {
  const canvas = dialog.locator(".cached-image-canvas");
  const image = canvas.locator("img");
  const control = name => dialog.getByRole("button", { name, exact: true });
  const geometry = () => canvas.evaluate(element => {
    const stage = element.getBoundingClientRect();
    const image = element.querySelector("img").getBoundingClientRect();
    return { stage: stage.toJSON(), image: image.toJSON() };
  });
  function near(value, expected, diagnostic) {
    assert.ok(Math.abs(value - expected) < 1, `${diagnostic}: ${value} ≠ ${expected}`);
  }
  function centered({ stage, image }) {
    near(image.x + image.width / 2, stage.x + stage.width / 2, "centred horizontally");
    near(image.y + image.height / 2, stage.y + stage.height / 2, "centred vertically");
  }
  const original = await geometry();
  centered(original);
  assert.ok(original.image.width <= original.stage.width + 1 && original.image.height <= original.stage.height + 1);
  assert.equal(await control("Zoom out").isDisabled(), true);

  await control("Zoom in").click();
  const zoomed = await geometry();
  near(zoomed.image.width, original.image.width * 1.5, "one zoom step");
  const x = zoomed.stage.x + zoomed.stage.width / 2, y = zoomed.stage.y + zoomed.stage.height / 2;
  await page.mouse.move(x, y); await page.mouse.down();
  await page.mouse.move(x - 180, y - 150); await page.mouse.up();
  const panned = await geometry();
  assert.ok(panned.image.x < zoomed.image.x && panned.image.y < zoomed.image.y);
  near(panned.image.right, panned.stage.right, "drag clamps to the right photo edge");
  near(panned.image.bottom, panned.stage.bottom, "drag clamps to the bottom photo edge");

  const beforeWheel = await image.getAttribute("style");
  assert.equal(await control("Rotate left").evaluate(element => element.dispatchEvent(new WheelEvent("wheel", {
    ctrlKey: true, deltaY: -120, bubbles: true, cancelable: true,
  }))), true, "wheel handling is local to the image canvas");
  assert.equal(await image.getAttribute("style"), beforeWheel);
  assert.equal(await canvas.evaluate(element => {
    const rect = element.getBoundingClientRect();
    return element.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, ctrlKey: true, bubbles: true, cancelable: true,
      clientX: rect.x + rect.width * .7, clientY: rect.y + rect.height / 2 }));
  }), false);
  // The wheel listener is native. Its React update may commit after
  // dispatchEvent returns, so check the same expected geometry at commit.
  await page.waitForFunction(width => {
    const photo = document.querySelector(".cached-image-canvas img");
    return photo && Math.abs(photo.getBoundingClientRect().width - width) < 1;
  }, panned.image.width * 1.15);
  const wheeled = await geometry();
  near(wheeled.image.width, panned.image.width * 1.15, "one pointer-anchored wheel step");
  assert.equal(await canvas.evaluate(element => element.dispatchEvent(new WheelEvent("wheel", {
    deltaY: -40, bubbles: true, cancelable: true,
  }))), false, "plain wheel pans a zoomed image");
  await page.waitForFunction(top => {
    const photo = document.querySelector(".cached-image-canvas img");
    return photo && Math.abs(photo.getBoundingClientRect().y - top) < 1;
  }, wheeled.image.y + 40);
  near((await geometry()).image.y, wheeled.image.y + 40, "plain wheel moves the picture");

  for (let step = 0; step < 6 && !await control("Zoom in").isDisabled(); ++step) await control("Zoom in").click();
  assert.equal(await control("Zoom in").isDisabled(), true);
  near((await geometry()).image.width, original.image.width * 6, "six times fit limit");
  await control("Close viewer").focus();
  await page.keyboard.press("r");
  await page.keyboard.press("0");
  const rotated = await geometry();
  centered(rotated);
  assert.ok(rotated.image.width < rotated.image.height, "quarter turn swaps the photo proportions");
  assert.ok(rotated.image.width <= rotated.stage.width + 1 && rotated.image.height <= rotated.stage.height + 1);
  assert.equal(await control("Fit image").isDisabled(), true);
  await page.keyboard.press("Equal");
  near((await geometry()).image.width, rotated.image.width * 1.5, "plus shortcut");
  await page.keyboard.press("Minus");
  near((await geometry()).image.width, rotated.image.width, "minus shortcut");
  await control("Rotate left").click();
  assert.ok((await geometry()).image.width > (await geometry()).image.height);

  await page.setViewportSize({ width: 375, height: 667 });
  await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru" }));
  const rotate = control("Повернуть влево");
  await rotate.scrollIntoViewIfNeeded();
  assert.equal(await rotate.evaluate(element => {
    const rect = element.getBoundingClientRect();
    const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
    return rect.left >= 0 && rect.right <= innerWidth && (hit === element || element.contains(hit));
  }), true);
  await rotate.click();
  await page.waitForFunction(() => {
    const body = document.querySelector(".cached-media-image-body")?.getBoundingClientRect();
    const photo = document.querySelector(".cached-image-canvas img")?.getBoundingClientRect();
    return body && photo && photo.height > photo.width && photo.top >= body.top - 1 && photo.bottom <= body.bottom + 1;
  });
  assert.equal(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1), true);
  if (screenshotDir) await page.screenshot({ path: join(screenshotDir, "cached-image-controls-ru-375.png"), fullPage: true });
  await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "en" }));
  await page.setViewportSize({ width: 1280, height: 900 });
  await control("Rotate left").waitFor();
}
