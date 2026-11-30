import assert from "node:assert/strict";

export async function clickVisibleMessageAction(page,label="View user profile"){
  // A mounted first row may be offscreen overscan. Responsive remeasurement can
  // unmount it while scrolling. Select an actually visible, unobstructed control
  // after History settles and retain its observed row identity for focus/click.
  const observed=await page.waitForFunction(label=>{
    const history=document.querySelector('.thread-scroll');if(!history||history.getAttribute('aria-busy')!=="false")return false;
    const clip=history.getBoundingClientRect();
    for(const control of history.querySelectorAll('.thread-message-actions button')){
      if(control.disabled||control.textContent.trim()!==label)continue;
      const box=control.getBoundingClientRect(),x=box.x+box.width/2,y=box.y+box.height/2;
      if(box.width<=0||box.height<=0||box.left<Math.max(clip.left,0)||box.right>Math.min(clip.right,innerWidth)
        ||box.top<Math.max(clip.top,0)||box.bottom>Math.min(clip.bottom,innerHeight))continue;
      const hit=document.elementFromPoint(x,y),row=control.closest('[data-message-id]');
      if(row?.dataset.messageId&&(hit===control||control.contains(hit)))return row.dataset.messageId;
    }
    return false;
  },label);
  const messageId=await observed.jsonValue();await observed.dispose();
  const control=page.locator('.thread-scroll').locator(`[data-message-id=${JSON.stringify(messageId)}]`).getByRole("button",{name:label,exact:true});
  await control.focus();const actual=await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2),history=element.closest('.thread-scroll');
    return {connected:element.isConnected,enabled:!element.disabled,focused:document.activeElement===element,unobstructed:hit===element||element.contains(hit),
      historyReady:history?.getAttribute('aria-busy')==="false",rect:{x:box.x,y:box.y,width:box.width,height:box.height},
      hitTag:hit?.tagName??null,activeTag:document.activeElement?.tagName??null,dialogs:document.querySelectorAll('dialog[open]').length};
  });assert.equal(actual.connected&&actual.enabled&&actual.focused&&actual.unobstructed&&actual.historyReady,true,
    "actual visible History action is enabled, keyboard focused and unobstructed: "+JSON.stringify({label,...actual}));
  await control.click();
}
export async function clickVisibleSenderProfile(page){await clickVisibleMessageAction(page);}
