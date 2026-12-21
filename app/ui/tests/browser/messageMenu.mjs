export const messageMenu = page => page.locator(".thread-action-menu");
export const messageTrigger = scope => scope.locator(".thread-action-trigger");

export function messageItem(page, label, checked = false) {
  return messageMenu(page).getByRole(checked ? "menuitemcheckbox" : "menuitem", { name: label, exact: true });
}

export async function chooseMessageAction(page, label, scope = page, checked = false) {
  await messageTrigger(scope).click();
  await messageItem(page, label, checked).click();
}
