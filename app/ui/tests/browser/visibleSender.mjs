import assert from "node:assert/strict";

export async function clickVisibleMessageAction(page,label="View user profile"){
  // A mounted first row may be offscreen overscan. Responsive remeasurement can
  // unmount it while scrolling. Pin this selection's History: row measurement
  // may replace buttons before focus, but adopting another scope is never ready.
  const deadline=Date.now()+30_000;
  const remaining=()=>{const timeout=deadline-Date.now();assert.ok(timeout>0,"visible History action did not stabilize before focus: "+label);return timeout;};
  const historyObserved=await page.waitForFunction(()=>{
    const history=document.querySelector('.thread-scroll');return history?.getAttribute('aria-busy')==="false"?history:false;
  },undefined,{timeout:remaining()});
  const history=historyObserved.asElement();assert.ok(history,"ready History is a DOM element");
  try{
    for(;;){
      const observed=await page.waitForFunction(({history,label})=>{
        if(!history.isConnected||document.querySelector('.thread-scroll')!==history)throw new Error("History selection changed before message action focus");
        if(history.getAttribute('aria-busy')!=="false")return false;
        const clip=history.getBoundingClientRect();
        for(const control of history.querySelectorAll('.thread-message-actions button')){
          if(control.disabled||control.textContent.trim()!==label)continue;
          const box=control.getBoundingClientRect(),x=box.x+box.width/2,y=box.y+box.height/2;
          if(box.width<=0||box.height<=0||box.left<Math.max(clip.left,0)||box.right>Math.min(clip.right,innerWidth)
            ||box.top<Math.max(clip.top,0)||box.bottom>Math.min(clip.bottom,innerHeight))continue;
          const hit=document.elementFromPoint(x,y),row=control.closest('[data-message-id]');
          if(row?.dataset.messageId&&(hit===control||control.contains(hit)))return control;
        }
        return false;
      },{history,label},{timeout:remaining()});
      const control=observed.asElement();assert.ok(control,"observed visible History action is a DOM element");
      try{
        // busy ends before virtual.measureElement/latest-page scroll settle.
        // Only a confirmed detach during pre-focus actionability can be adopted;
        // timeouts, obstruction and every failure after focus remain failures.
        try{await control.click({trial:true,timeout:remaining()});}
        catch(error){
          if(!error.message.includes("Element is not attached to the DOM")||await control.evaluate(element=>element.isConnected))throw error;
          continue;
        }
        const ready=await control.evaluate((element,history)=>({connected:element.isConnected,
          current:history.isConnected&&document.querySelector('.thread-scroll')===history&&element.closest('.thread-scroll')===history}),history);
        // A detach immediately after the trial is still before the single focus.
        if(!ready.connected)continue;
        assert.ok(ready.current,"message action still belongs to the selected History before focus");
        await control.focus();const actual=await control.evaluate((element,history)=>{
          const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2),owner=element.closest('.thread-scroll');
          return {connected:element.isConnected,enabled:!element.disabled,focused:document.activeElement===element,unobstructed:hit===element||element.contains(hit),
            historyReady:owner?.getAttribute('aria-busy')==="false",historyCurrent:owner===history&&document.querySelector('.thread-scroll')===history,
            rect:{x:box.x,y:box.y,width:box.width,height:box.height},
            hitTag:hit?.tagName??null,activeTag:document.activeElement?.tagName??null,dialogs:document.querySelectorAll('dialog[open]').length};
        },history);assert.equal(actual.connected&&actual.enabled&&actual.focused&&actual.unobstructed&&actual.historyReady&&actual.historyCurrent,true,
          "actual visible History action is enabled, keyboard focused and unobstructed: "+JSON.stringify({label,...actual}));
        await control.click();return;
      }finally{await observed.dispose();}
    }
  }finally{await historyObserved.dispose();}
}
export async function clickVisibleSenderProfile(page){await clickVisibleMessageAction(page);}
