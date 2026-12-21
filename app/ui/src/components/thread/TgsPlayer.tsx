import { useEffect, useRef, useState } from "react";
import { useChatAppearance } from "../../preferences/PreferencesProvider";

// Deliberately limited shape-only Lottie player. Unknown drawing operations fail
// closed instead of displaying an apparently successful, incomplete animation.
type Obj = Record<string, any>;
type Point = number[];
type Curve = { v: Point[]; i: Point[]; o: Point[]; c: boolean };
const unsupported = () => new Error("This reaction animation is not supported.");
const finite = (n: unknown): n is number => typeof n === "number" && Number.isFinite(n) && Math.abs(n) <= 1e6;

export function validateTgs(value: unknown): Obj {
  if (!value || typeof value !== "object") throw unsupported();
  const a = value as Obj;
  let nodes = 0, shapes = 0, vertices = 0;
  function walk(v: any, depth = 0) {
    if (++nodes > 100000 || depth > 32) throw unsupported();
    if (typeof v === "number" && !finite(v)) throw unsupported();
    if (Array.isArray(v)) { for (const x of v) walk(x, depth + 1); }
    else if (v && typeof v === "object") {
      for (const key of ["refId", "to", "ti", "sk", "sa", "tm", "masksProperties", "ef", "dashes"]) {
        if (key in v) throw unsupported();
      }
      if (typeof v.x === "string" || v.s === true) throw unsupported();
      if (Array.isArray(v.v)) {
        if (!Array.isArray(v.v) || !Array.isArray(v.i) || !Array.isArray(v.o) || v.v.length !== v.i.length || v.v.length !== v.o.length) throw unsupported();
        vertices += v.v.length;
        if (vertices > 4096 || v.v.length < 1) throw unsupported();
        for (const points of [v.v, v.i, v.o]) for (const p of points) if (!Array.isArray(p) || p.length !== 2 || !p.every(finite)) throw unsupported();
      }
      if (v.a === 1 && Array.isArray(v.k)) {
        if (!v.k.length || v.k.length > 512) throw unsupported();
        let last = -Infinity;
        for (const k of v.k) { if (!finite(k.t) || k.t <= last) throw unsupported(); last = k.t; }
      }
      for (const x of Object.values(v)) walk(x, depth + 1);
    }
  }
  walk(a);
  if (![a.w, a.h, a.fr, a.ip, a.op].every(finite) || a.w < 1 || a.h < 1 || a.w > 512 || a.h > 512 || a.fr < 1 || a.fr > 60 || a.ip < 0 || a.op <= a.ip || a.op - a.ip > 180 || (a.op-a.ip)/a.fr > 30) throw unsupported();
  if ((a.assets?.length ?? 0) || a.fonts || a.chars || !Array.isArray(a.layers) || a.layers.length < 1 || a.layers.length > 32) throw unsupported();
  function property(p: any, kind: "scalar" | "vector" | "color" | "path") {
    if (!p || typeof p !== "object" || ![0, 1, undefined].includes(p.a)) throw unsupported();
    const check = (v: any) => {
      if (kind === "scalar") { if (!(finite(v) || (Array.isArray(v) && v.length === 1 && finite(v[0])))) throw unsupported(); }
      else if (kind === "path") {
        const path = Array.isArray(v) ? v[0] : v;
        if (!path || !Array.isArray(path.v) || typeof path.c !== "boolean") throw unsupported();
      } else if (!Array.isArray(v) || v.length < (kind === "color" ? 3 : 2) || v.length > 4 || !v.every(finite)) throw unsupported();
    };
    if (p.a !== 1) check(p.k);
    else for (let n = 0; n < p.k.length; n++) {
      const k = p.k[n];
      if (k.s !== undefined) check(k.s);
      else if (n === 0 || p.k[n-1].e === undefined) throw unsupported();
      if (k.e !== undefined) check(k.e);
      if (k.i || k.o) for (let dimension = 0; dimension < 4; dimension++) eased(0.5, k.o, k.i, dimension);
      if (n + 1 < p.k.length && k.h !== 1 && k.e === undefined && p.k[n+1].s === undefined) throw unsupported();
    }
  }
  function properties(o: Obj, fields: Record<string, "scalar" | "vector" | "color" | "path">) {
    for (const [key, kind] of Object.entries(fields)) if (o[key] !== undefined) property(o[key],kind);
  }
  function transformProperties(k: Obj) {
    if (!k || k.rx || k.ry || k.rz || k.or) throw unsupported();
    properties(k,{p:"vector",a:"vector",s:"vector",r:"scalar",o:"scalar"});
  }
  function items(list: any) {
    if (!Array.isArray(list)) throw unsupported();
    for (const s of list) {
      if (++shapes > 512 || !["gr", "sh", "el", "rc", "fl", "st", "tr"].includes(s.ty)) throw unsupported();
      if (s.ty === "gr") items(s.it);
      if (s.ty === "st" && s.d?.length) throw unsupported();
      if (s.ty === "tr") transformProperties(s);
      if (s.ty === "sh") property(s.ks,"path");
      if (s.ty === "el" || s.ty === "rc") { property(s.p,"vector"); property(s.s,"vector"); properties(s,{r:"scalar"}); }
      if ((s.ty === "fl" || s.ty === "st") && list.slice(0,list.indexOf(s)).some((item: Obj)=>item.ty==="gr")) throw unsupported();
      if (s.ty === "fl" || s.ty === "st") { property(s.c,"color"); properties(s,{o:"scalar",w:"scalar"}); }
      if (s.bm || (s.d !== undefined && s.ty !== "st" && ![1,2,3].includes(s.d))) throw unsupported();
    }
  }
  for (const l of a.layers) {
    if (l.ty !== 4 || l.ddd || l.parent !== undefined || l.tt || l.td || l.ao || l.bm || l.hasMask || (l.sr !== undefined && l.sr !== 1) || !l.ks) throw unsupported();
    transformProperties(l.ks);
    items(l.shapes);
  }
  return a;
}

function mix(a: any, b: any, t: number): any {
  if (typeof a === "number" && typeof b === "number") return a + (b - a) * t;
  if (Array.isArray(a) && Array.isArray(b) && a.length === b.length) return a.map((v, i) => mix(v, b[i], t));
  if (a?.v && b?.v && a.v.length === b.v.length && a.c === b.c) return { v: mix(a.v, b.v, t), i: mix(a.i, b.i, t), o: mix(a.o, b.o, t), c: a.c };
  throw unsupported();
}
const first = (v: any) => Array.isArray(v) ? v[0] : v;
function eased(t: number, out: any, input: any, index: number) {
  const component = (v: any) => Array.isArray(v) ? v[index] ?? v[0] : v;
  if (!out || !input) return t;
  const x1 = component(out.x), y1 = component(out.y), x2 = component(input.x), y2 = component(input.y);
  if (![x1, y1, x2, y2].every(finite) || x1 < 0 || x1 > 1 || x2 < 0 || x2 > 1) throw unsupported();
  const bez = (s: number, a: number, b: number) => 3 * (1-s) ** 2 * s * a + 3 * (1-s) * s*s * b + s**3;
  let low = 0, high = 1;
  for (let n = 0; n < 16; n++) { const mid = (low+high)/2; if (bez(mid, x1, x2) < t) low = mid; else high = mid; }
  return bez((low+high)/2, y1, y2);
}

export function tgsValue(prop: any, frame: number, fallback: any): any {
  if (!prop) return fallback;
  if (prop.s === true) throw unsupported(); // Separate position dimensions.
  if (prop.a !== 1) return prop.k ?? fallback;
  const keys = prop.k;
  let n = 0;
  while (n + 1 < keys.length && keys[n + 1].t <= frame) n++;
  const k = keys[n], next = keys[n + 1];
  const start = k.s ?? keys[Math.max(0, n-1)].e;
  if (!next || frame <= k.t || k.h === 1) return start;
  const end = k.e ?? next.s;
  const t = Math.max(0, Math.min(1, (frame-k.t)/(next.t-k.t)));
  if (Array.isArray(start) && typeof start[0] === "number") return start.map((v: number, i: number) => mix(v, end[i], eased(t, k.o, k.i, i)));
  return mix(start, end, eased(t, k.o, k.i, 0));
}
const scalar = (p: any, f: number, fallback: number) => Number(first(tgsValue(p, f, fallback)));
function transform(ctx: CanvasRenderingContext2D, k: Obj, f: number) {
  const p = tgsValue(k.p, f, [0,0]), a = tgsValue(k.a, f, [0,0]), s = tgsValue(k.s, f, [100,100]);
  ctx.translate(p[0], p[1]); ctx.rotate(scalar(k.r, f, 0) * Math.PI / 180); ctx.scale(s[0]/100, s[1]/100); ctx.translate(-a[0], -a[1]);
  ctx.globalAlpha *= Math.max(0,Math.min(1,scalar(k.o, f, 100)/100));
}
function geometry(ctx: CanvasRenderingContext2D, s: Obj, f: number) {
  if (s.ty === "sh") {
    const raw = tgsValue(s.ks, f, null); const p: Curve = Array.isArray(raw) ? raw[0] : raw;
    if (!p?.v?.length) throw unsupported();
    ctx.moveTo(p.v[0][0], p.v[0][1]);
    const length = p.c ? p.v.length : p.v.length-1;
    for (let i=0; i<length; i++) { const j=(i+1)%p.v.length; ctx.bezierCurveTo(p.v[i][0]+p.o[i][0], p.v[i][1]+p.o[i][1], p.v[j][0]+p.i[j][0], p.v[j][1]+p.i[j][1], p.v[j][0], p.v[j][1]); }
    if (p.c) ctx.closePath();
  } else {
    const p = tgsValue(s.p, f, [0,0]), size = tgsValue(s.s, f, [0,0]);
    const w=Math.abs(size[0]), h=Math.abs(size[1]);
    if (s.ty === "el") { ctx.moveTo(p[0]+w/2,p[1]); ctx.ellipse(p[0],p[1],w/2,h/2,0,0,Math.PI*2,s.d===3); ctx.closePath(); }
    else {
      const x=p[0]-w/2,y=p[1]-h/2,r=Math.min(w/2,h/2,Math.max(0,scalar(s.r,f,0)));
      // Canvas roundRect has winding determined by the sign of width.
      ctx.roundRect(s.d===3 ? x+w : x,y,s.d===3 ? -w : w,h,r);
    }
  }
}
function group(ctx: CanvasRenderingContext2D, list: Obj[], f: number) {
  ctx.save();
  try {
    const tr=list.find(s=>s.ty==="tr"); if(tr) transform(ctx,tr,f);
    for(let i=list.length-1;i>=0;i--) {
      const s=list[i]; if(s.hd) continue;
      if(s.ty==="gr") { group(ctx,s.it,f); continue; }
      if(s.ty!=="fl" && s.ty!=="st") continue;
      ctx.beginPath();
      for(let j=0;j<i;j++) if(!list[j].hd && ["sh","rc","el"].includes(list[j].ty)) geometry(ctx,list[j],f);
      const color=tgsValue(s.c,f,[0,0,0,1]);
      const style=`rgba(${color.slice(0,3).map((v:number)=>Math.round(Math.max(0,Math.min(1,v))*255)).join(",")},${color[3]??1})`;
      ctx.save(); ctx.globalAlpha*=Math.max(0,Math.min(1,scalar(s.o,f,100)/100));
      if(s.ty==="fl") { ctx.fillStyle=style; ctx.fill(s.r===2 ? "evenodd" : "nonzero"); }
      else { ctx.strokeStyle=style; ctx.lineWidth=scalar(s.w,f,1); ctx.lineCap=(["butt","round","square"] as CanvasLineCap[])[(s.lc??1)-1]??"butt"; ctx.lineJoin=(["miter","round","bevel"] as CanvasLineJoin[])[(s.lj??1)-1]??"miter"; ctx.miterLimit=s.ml??4; ctx.stroke(); }
      ctx.restore();
    }
  } finally { ctx.restore(); }
}
export function renderTgsFrame(ctx: CanvasRenderingContext2D, a: Obj, frame: number) {
  ctx.clearRect(0,0,a.w,a.h);
  for(const l of [...a.layers].reverse()) {
    if(l.hd || frame<(l.ip??a.ip) || frame>=(l.op??a.op)) continue;
    ctx.save(); try { transform(ctx,l.ks,frame-(l.st??0)); group(ctx,l.shapes,frame-(l.st??0)); } finally { ctx.restore(); }
  }
}

export function TgsPlayer({ data, label, onError }: { data: unknown; label: string; onError?: () => void }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const errorCallback = useRef(onError);
  errorCallback.current = onError;
  const allowMotion = useChatAppearance().animationDuration > 0;
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");
  useEffect(() => {
    let frameRequest = 0;
    let failed = false;
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    const element = canvas.current;
    function showError() {
      failed = true;
      cancelAnimationFrame(frameRequest);
      setStatus("error");
      errorCallback.current?.();
    }
    try {
      const context = element?.getContext("2d");
      if (!element || !context) throw unsupported();
      const animation = validateTgs(data);
      const firstFrame: number = animation.ip;
      const endFrame: number = animation.op;
      const frameRate: number = animation.fr;
      const lastFrame = Math.max(firstFrame, endFrame - 0.001);
      element.width = animation.w;
      element.height = animation.h;
      const restart = () => {
        if (failed) return;
        cancelAnimationFrame(frameRequest);
        try {
          renderTgsFrame(context, animation, firstFrame);
          if (!allowMotion || motion.matches) return;
          const startTime = performance.now();
          const draw = (now: number) => {
            try {
              const frame = firstFrame + Math.max(0, now - startTime) * frameRate / 1000;
              renderTgsFrame(context, animation, Math.min(frame, lastFrame));
              if (frame < lastFrame) frameRequest = requestAnimationFrame(draw);
            } catch { showError(); }
          };
          frameRequest = requestAnimationFrame(draw);
        } catch { showError(); }
      };
      restart();
      if (!failed) setStatus("ready");
      motion.addEventListener("change", restart);
      return () => {
        cancelAnimationFrame(frameRequest);
        motion.removeEventListener("change", restart);
      };
    } catch { showError(); }
  }, [allowMotion, data]);
  return <div aria-busy={status === "loading"}>
    <canvas ref={canvas} role="img" aria-label={label} hidden={status !== "ready"} />
  </div>;
}
