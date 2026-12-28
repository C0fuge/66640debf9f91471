import { defaultChatAppearance, type ChatAppearance } from "./appearance";
import type { AppPreferences } from "./model";
import { namedPalettes,namedPaletteIds,paletteMode,resolvePalette,type NamedPaletteId,type PaletteMode } from "./palettes";
const dark={surface:"#20252a",text:"#e9edef",muted:"#abb3b8",border:"#343a40",canvas:"#191d21",rail:"#171b1e",selected:"#30383b",quiet:"#8e999e",
  "avatar-tone-0":"#3d4856","avatar-tone-0-ink":"#c2d4ed","avatar-tone-1":"#46414e","avatar-tone-1-ink":"#dbcae7","avatar-tone-2":"#4b423b","avatar-tone-2-ink":"#e5cbb7","avatar-tone-3":"#364a47","avatar-tone-3-ink":"#c0dfd5","avatar-tone-4":"#4c3e43","avatar-tone-4-ink":"#edccd6",
  "rail-active":"#22282c","rail-hover":"#2a3034","avatar-surface":"#30383d","avatar-border":"#424b50","thread-avatar-surface":"#292f35",
  "control-bg":"#191d21","control-border":"#495058",overlay:"#0b0e12b8",shadow:"#00000066",
  "danger-bg":"#342a2a","danger-border":"#684848","danger-text":"#f3b2a6",
  "warning-bg":"#342d2c","warning-border":"#51433f","warning-text":"#e4cbc2","success-text":"#9dd6b0",
  "status-offline":"#899194","status-online":"#86be9e","bubble-in":"#292f35","bubble-out":"#303c41"};
const light:Record<keyof typeof dark,string>={surface:"#ffffff",text:"#172126",muted:"#4e5e67",border:"#cbd3d8",canvas:"#f2f4f6",rail:"#e9edf0",selected:"#e3e9ed",quiet:"#5d6d76",
  "avatar-tone-0":"#dbe6f2","avatar-tone-0-ink":"#263e5d","avatar-tone-1":"#e9e0ef","avatar-tone-1-ink":"#513a62","avatar-tone-2":"#eee1d5","avatar-tone-2-ink":"#5f432e","avatar-tone-3":"#dcece6","avatar-tone-3-ink":"#295448","avatar-tone-4":"#efdde4","avatar-tone-4-ink":"#63364a",
  "rail-active":"#dce3e8","rail-hover":"#e0e7ec","avatar-surface":"#dbe3e8","avatar-border":"#aab9c3","thread-avatar-surface":"#e3e8ed",
  "control-bg":"#f7f9fa","control-border":"#9aa9b3",overlay:"#17212b80",shadow:"#17212b33",
  "danger-bg":"#ffedeb","danger-border":"#c08078","danger-text":"#8b291f",
  "warning-bg":"#fff2dd","warning-border":"#b89251","warning-text":"#6b4918","success-text":"#256540",
  "status-offline":"#6d7b82","status-online":"#347249","bubble-in":"#ffffff","bubble-out":"#e2eee8"};
const parts=(color:string)=>[1,3,5].map(index=>parseInt(color.slice(index,index+2),16));
function luminance(color:string){return parts(color).map(value=>{const c=value/255;return c<=0.04045?c/12.92:((c+0.055)/1.055)**2.4;})
  .reduce((sum,value,index)=>sum+value*[0.2126,0.7152,0.0722][index],0);}
export function contrast(left:string,right:string){const a=luminance(left),b=luminance(right);return (Math.max(a,b)+0.05)/(Math.min(a,b)+0.05);}
export function foreground(fill:string){return contrast(fill,"#000000")>=contrast(fill,"#ffffff")?"#000000":"#ffffff";}
function mix(color:string,toward:string,amount:number){const a=parts(color),b=parts(toward);return "#"+a.map((value,index)=>Math.round(value+(b[index]-value)*amount).toString(16).padStart(2,"0")).join("");}
function readableAccent(accent:string,fills:string[],minimum=4.5){
  if(fills.every(fill=>contrast(accent,fill)>=minimum))return accent;
  const target=foreground(fills[0]);for(let step=1;step<=64;++step){const color=mix(accent,target,step/64);if(fills.every(fill=>contrast(color,fill)>=minimum))return color;}return target;
}
type BaseTokens = Record<keyof typeof dark,string>;
const avatarTones = [0, 1, 2, 3, 4] as const;
export function avatarTone(id: string) {
  let hash = 0;
  for (const letter of id) hash = (hash * 31 + letter.charCodeAt(0)) | 0;
  return Math.abs(hash) % avatarTones.length;
}

function quoteAccents(direction: "in" | "out", palette: BaseTokens, fill: string, ink: string) {
  const surfaces = [mix(fill, ink, .06), mix(fill, ink, .1)];
  return Object.fromEntries(avatarTones.map(tone => [
    `bubble-${direction}-quote-${tone}`, readableAccent(palette[`avatar-tone-${tone}-ink`], surfaces),
  ]));
}

function namedMap(id:NamedPaletteId):BaseTokens {
  const source=namedPalettes[id],fallback=source.mode==="light"?light:dark;
  const fills=[source.surface,source.canvas,source.selected];
  const muted=readableAccent(source.muted,fills),border=readableAccent(fallback.border,[source.surface,source.selected],3);
  return {...fallback,surface:source.surface,rail:source.surface,canvas:source.canvas,selected:source.selected,
    text:readableAccent(source.text,fills),muted,quiet:muted,border,
    "rail-active":source.selected,"rail-hover":mix(source.surface,source.selected,.5),
    "control-bg":source.selected,"control-border":border,"thread-avatar-surface":source.selected,
    "bubble-in":source.incoming,"bubble-out":source.outgoing};
}
// Each named entry is complete; semantic status/overlay/avatar roles are independent
// of both the palette's suggested accent and the user's chosen accent.
const namedMaps=Object.fromEntries(namedPaletteIds.map(id=>[id,namedMap(id)])) as Record<NamedPaletteId,BaseTokens>;
export function themeTokens(preferences: AppPreferences, system: PaletteMode = "dark"): Record<string, string> {
  const palette = resolvePalette(preferences.theme, system);
  const source = palette === "dark" || palette === "light" ? null : namedPalettes[palette];
  const base = palette === "light" ? light : palette === "dark" ? dark : namedMaps[palette];
  const incoming=preferences.incomingBubble??base["bubble-in"],outgoing=preferences.outgoingBubble??base["bubble-out"];
  const incomingInk=source&&preferences.incomingBubble===null?readableAccent(source.incomingInk,[incoming]):foreground(incoming);
  const outgoingInk=source&&preferences.outgoingBubble===null?readableAccent(source.outgoingInk,[outgoing]):foreground(outgoing);
  return {...base,...quoteAccents("in",base,incoming,incomingInk),...quoteAccents("out",base,outgoing,outgoingInk),
    "thread-pattern-ink":mix(base.canvas,base.text,.075),"bubble-in":incoming,"bubble-out":outgoing,accent:preferences.accent,"accent-ink":foreground(preferences.accent),
    "accent-text":readableAccent(preferences.accent,[base.surface,base.canvas,base.rail,base.selected]),
    "bubble-in-ink":incomingInk,"bubble-out-ink":outgoingInk,
    "bubble-in-muted":readableAccent(source?.incomingDate??base.muted,[incoming]),"bubble-out-muted":readableAccent(source?.outgoingDate??base.muted,[outgoing]),
    "bubble-in-accent":readableAccent(preferences.accent,[incoming]),"bubble-out-accent":readableAccent(preferences.accent,[outgoing])};
}
function applyAppearance(root: HTMLElement, appearance: ChatAppearance) {
  root.dataset.avatarShape = appearance.avatarShape;
  root.dataset.chatBackground = appearance.chatBackground;
  root.dataset.compactChatList = String(appearance.compactChatList);
  root.style.setProperty("--bubble-radius", `${appearance.bubbleRadius}px`);
  root.style.setProperty("--message-text-size", `${appearance.messageTextSize / 14}rem`);
  root.style.setProperty("--bubble-width", `${appearance.bubbleWidth}%`);
  root.style.setProperty("--bubble-width-cap", `${48 * appearance.bubbleWidth / defaultChatAppearance.bubbleWidth}rem`);
  root.style.setProperty("--app-motion-duration", `${appearance.animationDuration}ms`);
}

export function applyTheme(preferences: AppPreferences, system: PaletteMode) {
  const root = document.documentElement;
  const palette = resolvePalette(preferences.theme, system);
  const mode = paletteMode(palette);
  for (const [key, value] of Object.entries(themeTokens(preferences, system))) {
    root.style.setProperty(`--${key}`, value);
  }
  root.dataset.theme = mode;
  root.dataset.palette = palette;
  applyAppearance(root, preferences.appearance ?? defaultChatAppearance);
  root.style.colorScheme = mode;
  root.lang = preferences.locale;
}
