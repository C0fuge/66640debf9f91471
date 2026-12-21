import assert from "node:assert/strict";
import { messageItem, messageMenu } from "./messageMenu.mjs";

export async function clickVisibleMessageAction(page,label="View user profile",{checkFocusRetention=false}={}){
  // A mounted first row may be offscreen overscan. Responsive remeasurement can
  // unmount it while scrolling. Pin this selection's History: row measurement
  // may replace buttons before focus, but adopting another scope is never ready.
  const deadline=Date.now()+30_000;
  const remaining=()=>{const timeout=deadline-Date.now();assert.ok(timeout>0,"visible History action did not stabilize before focus: "+label);return timeout;};
  const historyObserved=await page.waitForFunction(()=>{
    const history=document.querySelector('.thread-scroll');return history?.getAttribute('aria-busy')==="false"?history:false;
  },undefined,{timeout:remaining()});
  const history=historyObserved.asElement();assert.ok(history,"ready History is a DOM element");
  let historyError;
  const checkedRows = [];
  try{
    for(;;){
      const observed=await page.waitForFunction(({history,checkedRows})=>{
        if(!history.isConnected||document.querySelector('.thread-scroll')!==history)throw new Error("History selection changed before message action focus");
        if(history.getAttribute('aria-busy')!=="false")return false;
        const clip=history.getBoundingClientRect();
        for(const control of history.querySelectorAll('.thread-action-trigger')){
          if(control.disabled)continue;
          const box=control.getBoundingClientRect(),x=box.x+box.width/2,y=box.y+box.height/2;
          if(box.width<=0||box.height<=0||box.left<Math.max(clip.left,0)||box.right>Math.min(clip.right,innerWidth)
            ||box.top<Math.max(clip.top,0)||box.bottom>Math.min(clip.bottom,innerHeight))continue;
          const hit=document.elementFromPoint(x,y),row=control.closest('[data-message-id]');
          if(row?.dataset.messageRow&&!checkedRows.includes(row.dataset.messageRow)&&(hit===control||control.contains(hit)))return control;
        }
        return false;
      },{history,checkedRows},{timeout:remaining()});
      const control=observed.asElement();assert.ok(control,"observed visible History action is a DOM element");
      let probe,actionError;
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
        probe=await control.evaluateHandle((element,history)=>{
          const row=element.closest('[data-index]'),events=[];
          const sample=phase=>{
            const box=element.getBoundingClientRect(),indexes=[...history.querySelectorAll('[data-index]')].map(row=>Number(row.dataset.index));
            const value={phase,connected:element.isConnected,rowConnected:row?.isConnected,focused:document.activeElement===element,
              historyCurrent:history.isConnected&&document.querySelector('.thread-scroll')===history,busy:history.getAttribute('aria-busy'),
              scrollTop:history.scrollTop,clientHeight:history.clientHeight,scrollHeight:history.scrollHeight,rowIndex:row?.dataset.index,
              mountedRange:[Math.min(...indexes),Math.max(...indexes)],mountedCount:indexes.length,
              rect:{x:box.x,y:box.y,width:box.width,height:box.height}};
            if(events.length===24)events.splice(1,1);events.push(value);return value;
          };
          const scroll=()=>sample('scroll'),blur=()=>sample('focusout');
          const observer=new MutationObserver(records=>{
            if(records.some(record=>[...record.removedNodes].some(node=>node===row||node.contains(element))))sample('row-removed');
          });
          history.addEventListener('scroll',scroll);element.addEventListener('focusout',blur);observer.observe(history,{childList:true,subtree:true});
          sample('before-focus');
          return {sample,events,stop(){observer.disconnect();history.removeEventListener('scroll',scroll);element.removeEventListener('focusout',blur);}};
        },history);
        await control.focus();const actual=await control.evaluate((element,history)=>{
          const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2),owner=element.closest('.thread-scroll');
          return {connected:element.isConnected,enabled:!element.disabled,focused:document.activeElement===element,unobstructed:hit===element||element.contains(hit),
            historyReady:owner?.getAttribute('aria-busy')==="false",historyCurrent:owner===history&&document.querySelector('.thread-scroll')===history,
            rect:{x:box.x,y:box.y,width:box.width,height:box.height},
            hitTag:hit?.tagName??null,activeTag:document.activeElement?.tagName??null,dialogs:document.querySelectorAll('dialog[open]').length};
        },history);assert.equal(actual.connected&&actual.enabled&&actual.focused&&actual.unobstructed&&actual.historyReady&&actual.historyCurrent,true,
          "actual visible History action is enabled, keyboard focused and unobstructed: "+JSON.stringify({label,...actual}));
        await probe.evaluate(probe=>probe.sample('after-focus'));
        const rowKey = await control.evaluate(element => element.closest('[data-message-row]').dataset.messageRow);
        await control.click();
        await messageMenu(page).waitFor({ timeout: remaining() });
        const action = messageItem(page, label);
        if (!await action.count()) {
          checkedRows.push(rowKey);
          await page.keyboard.press("Escape");
          continue;
        }
        if(checkFocusRetention){
          await page.keyboard.press("Escape");
          // A real wheel scroll moves the virtual range beyond this focused row's
          // overscan. Before focus retention, that React commit removes this exact
          // DOM control and drops focus to body, even though its trial had passed.
          const start=await control.evaluate((element,history)=>({index:Number(element.closest('[data-index]').dataset.index),
            height:history.scrollHeight,clip:history.getBoundingClientRect().toJSON()}),history);
          assert.ok(start.index>16,'focus retention regression starts in the latest virtual range');
          await page.mouse.move(start.clip.x+start.clip.width/2,start.clip.y+start.clip.height/2);
          await page.mouse.wheel(0,-start.height);
          await page.waitForFunction(history=>history.scrollTop<=1&&history.querySelector('[data-index="0"]'),history,{timeout:remaining()});
          const retained=await probe.evaluate(probe=>probe.sample('range-moved-away'));
          assert.equal(retained.connected&&retained.focused,true,'scrolling the virtual range preserves the original focused History control: '+JSON.stringify(retained));
          assert.ok(retained.mountedCount<30,'focus retention keeps one row, not the whole History');
          await control.scrollIntoViewIfNeeded({timeout:remaining()});
          assert.equal(await control.evaluate(element=>element.isConnected&&document.activeElement===element),true,'ordinary scrolling returns to the same focused control');
          await probe.evaluate(probe=>probe.sample('returned-to-control'));
          await control.click();
        }
        await action.click({timeout:remaining()});
        if(checkFocusRetention)console.info('History focus retention passed: original DOM control survived scrolling beyond overscan, returned and accepted an ordinary click.');
        return;
      }catch(error){
        actionError=error;
        if(probe){
          try{console.error('History action focus trace:',JSON.stringify({label,events:await probe.evaluate(probe=>{probe.sample('failure');return probe.events;})}));}
          catch(diagnostic){console.error('History action focus trace unavailable:',diagnostic.message);}
        }
        throw error;
      }finally{
        try{if(probe){await probe.evaluate(probe=>probe.stop());await probe.dispose();}await observed.dispose();}
        catch(cleanup){if(!actionError)throw cleanup;console.error('History action diagnostic cleanup failed:',cleanup.message);}
      }
    }
  }catch(error){historyError=error;throw error;}
  finally{
    try{await historyObserved.dispose();}
    catch(cleanup){if(!historyError)throw cleanup;console.error('History action scope cleanup failed:',cleanup.message);}
  }
}
export async function clickVisibleSenderProfile(page){await clickVisibleMessageAction(page);}
