import assert from "node:assert/strict";

export function accountActionToggle(page) {
  return page.getByRole("button", { name: /^(More account actions|Другие действия аккаунта)$/ });
}

export async function openAccountActions(page) {
  const toggle = accountActionToggle(page);
  if (await toggle.getAttribute("aria-expanded") !== "true") await toggle.click();
  const actions = page.locator(".account-more-actions");
  await actions.waitFor({ state: "visible" });
  return actions;
}

export async function chooseAccountAction(page, name) {
  const actions = await openAccountActions(page);
  await actions.getByRole("button", { name, exact: true }).click();
}

export async function checkAccountActionDisclosure(page) {
  const toggle = accountActionToggle(page);
  const actions = page.locator(".account-more-actions");
  const pastAttempts = actions.getByRole("button", { name: "Past sticker attempts", exact: true });
  const priorAttempts = await page.evaluate(() => window.actionFixture.pastStickerCalls());
  assert.equal(await toggle.getAttribute("aria-expanded"), "false");
  assert.equal(await pastAttempts.count(), 0, "account tools are concealed until deliberately disclosed");
  await toggle.press("Enter");
  await pastAttempts.waitFor();
  assert.equal(await pastAttempts.evaluate(element => element === document.activeElement), true);
  await page.keyboard.press("Escape");
  await actions.waitFor({ state: "hidden" });
  assert.equal(await toggle.evaluate(element => element === document.activeElement), true);

  const viewport = page.viewportSize();
  try {
    await page.setViewportSize({ width: 375, height: 667 });
    await openAccountActions(page);
    await pastAttempts.click({ trial: true });
    const popup = await actions.boundingBox();
    assert.ok(popup && popup.x >= 0 && popup.y >= 0 && popup.x + popup.width <= 375 && popup.y + popup.height <= 667,
      "the account actions fit the narrow viewport");
    await page.locator(".app-name").click();
    await actions.waitFor({ state: "hidden" });
    await toggle.press("Enter");
    await pastAttempts.waitFor();
    await page.keyboard.press("Enter");
    const history = page.getByRole("dialog", { name: "Past sticker attempts", exact: true });
    await history.waitFor();
    await actions.waitFor({ state: "hidden" });
    await history.getByRole("button", { name: "Close", exact: true }).click();
    await history.waitFor({ state: "hidden" });
    assert.equal(await toggle.evaluate(element => element === document.activeElement), true);
    assert.deepEqual(await page.evaluate(() => window.actionFixture.pastStickerCalls()), priorAttempts,
      "opening the account actions and receipt dialog performs no history IO");
  } finally {
    if (viewport) await page.setViewportSize(viewport);
  }
}
