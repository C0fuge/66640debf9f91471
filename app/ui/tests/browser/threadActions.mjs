export function threadActionsButton(page) {
  return page.locator(".thread-header").getByRole("button", {
    name: /^(More conversation actions|Другие действия с перепиской)$/,
  });
}

export function threadAction(page, name) {
  return page.locator(".thread-action-list").getByRole("button", { name, exact: true, includeHidden: true });
}

export async function openThreadActions(page) {
  const button = threadActionsButton(page);
  if (await button.getAttribute("aria-expanded") !== "true") await button.click();
}

export async function pressThreadAction(page, name) {
  await openThreadActions(page);
  await threadAction(page, name).click();
}
