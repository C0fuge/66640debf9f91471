import assert from "node:assert/strict";
import test from "node:test";
import { renderTgsFrame, tgsValue, validateTgs } from "../src/components/thread/TgsPlayer";

const value = (k: unknown) => ({ a: 0, k });
function animation() {
  return { v: "5.7.4", w: 128, h: 128, fr: 30, ip: 0, op: 60, assets: [], layers: [
    { ty: 4, ip: 0, op: 60, ks: { p: { a: 1, k: [
      { t: 0, s: [0,0], e: [100,0], o: { x: [0.33], y: [0.33] }, i: { x: [0.67], y: [0.67] } }, { t: 60, s: [100,0] },
    ] }, a: value([0,0]), s: value([100,100]), o: value(100), r: value(0) }, shapes: [
      { ty: "gr", it: [{ ty: "el", p: value([16,16]), s: value([24,24]) }, { ty: "fl", c: value([1,0,0,1]), o: value(100) }, { ty: "tr", p: value([0,0]) }] },
    ] },
  ] };
}

test("shape animation accepts root version and temporal easing and changes rendered frame", () => {
  const a=validateTgs(animation());
  const translations: number[][]=[];
  const ctx = new Proxy({ globalAlpha: 1 }, { get(target,key) {
    if(key==="translate")return (x:number,y:number)=>translations.push([x,y]);
    return key in target ? target[key as keyof typeof target] : ()=>{};
  }, set(target,key,v){ (target as Record<PropertyKey,unknown>)[key]=v; return true; } }) as unknown as CanvasRenderingContext2D;
  renderTgsFrame(ctx,a,0); assert.equal(translations[0][0],0);
  translations.length=0; renderTgsFrame(ctx,a,30); assert.ok(Math.abs(translations[0][0]-50)<0.01);
});

test("hold and path keyframes retain hold semantics and morph paths", () => {
  assert.deepEqual(tgsValue({a:1,k:[{t:0,s:[2],e:[9],h:1},{t:10,s:[9]}]},5,null),[2]);
  const p={c:true,v:[[0,0],[1,1]],i:[[0,0],[0,0]],o:[[0,0],[0,0]]};
  const q={...p,v:[[10,0],[11,1]]};
  assert.equal(tgsValue({a:1,k:[{t:0,s:[p],e:[q]},{t:10,s:[q]}]},5,null)[0].v[0][0],5);
});

test("unsupported drawing and malformed animation properties fail explicitly", () => {
  for(const mutate of [
    (a:any)=>a.layers[0].shapes.push({ty:"tm"}),
    (a:any)=>a.assets.push({id:"image"}),
    (a:any)=>a.layers[0].ks.p.x="expression()",
    (a:any)=>a.layers[0].ks.p.k[0].to=[1,1],
    (a:any)=>a.layers[0].ks.p.k[0].s=["bad",0],
    (a:any)=>a.layers[0].ks.p.k[0].o.x=[2],
    (a:any)=>a.w=513,
    (a:any)=>a.op=181,
  ]) { const a=animation(); mutate(a); assert.throws(()=>validateTgs(a),/not supported/); }
});
