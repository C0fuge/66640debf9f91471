// Focused synthetic UI check. Run from app/ui with playwright-core/Chromium available.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { createServer } from "vite";
const { chromium }=createRequire(import.meta.url)("playwright-core");
const server=await createServer({server:{host:"127.0.0.1",port:53189,strictPort:true,open:false}});
let browser;
try {
  await server.listen();
  browser=await chromium.launch({executablePath:process.env.CH_CHROMIUM,headless:true});
  const page=await browser.newPage();
  const errors=[];page.on("pageerror",error=>errors.push(error.name));
  await page.route("**/src/main.tsx",route=>route.fulfill({contentType:"text/javascript",body:'import "/tests/browser/appLockFixture.tsx";'}));
  await page.goto(server.resolvedUrls.local[0]);
  const unlock=async()=>{await page.getByLabel("Passcode",{exact:true}).fill("2468");await page.getByRole("button",{name:"Unlock",exact:true}).click();await page.locator("[data-private-surface]").waitFor();};
  assert.equal(await page.locator("[data-private-surface],[data-private-portal]").count(),0,"Startup must not mount private content");
  assert.equal(await page.getByLabel("Passcode",{exact:true}).getAttribute("type"),"password");
  await unlock();await page.getByLabel("Draft",{exact:true}).fill("Synthetic unsent draft");
  await page.getByRole("button",{name:"Passcode",exact:true}).click();
  const existing=await page.getByLabel("Existing passcode",{exact:true}).elementHandle();
  await existing.fill("2468");
  await page.keyboard.press("Control+l");
  await page.getByRole("heading",{name:"Contact Hub is locked"}).waitFor();
  assert.equal(await page.locator("[data-private-surface],[data-private-portal],[role=dialog],video").count(),0,"Lock closes portals, dialogs and media");
  assert.equal(await existing.evaluate(input=>input.value),"","Detached passcode inputs must be cleared");
  await unlock();assert.equal(await page.getByLabel("Draft",{exact:true}).inputValue(),"","Unlock mounts a fresh private tree");
  await page.getByRole("button",{name:"Passcode",exact:true}).click();
  await page.getByLabel("Existing passcode",{exact:true}).fill("2468");
  await page.getByRole("button",{name:"Remove passcode",exact:true}).click();
  await page.getByRole("dialog").waitFor({state:"detached"});
  await page.keyboard.press("Control+l");assert.equal(await page.locator("[data-private-surface]").count(),1);
  assert.deepEqual(errors,[]);
  console.log("app-lock-browser: PASS startup/Ctrl+L/private unmount/secret clearing/removal");
} finally {await browser?.close();await server.close();}
