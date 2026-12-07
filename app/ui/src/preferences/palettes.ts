// Fixed source colors from the legacy palette constants. No hue shifting or CSS input.
export const themeIds = ["dark","light","day","day_blue","sakura","sunrise","lavender","night","night_green","midnight_violet","deep_forest","ocean","rose_night","amoled"] as const;
type PaletteId = typeof themeIds[number];
export type ThemeId = PaletteId | "system";
export type PaletteMode = "dark" | "light";
export const isThemeId = (value:unknown):value is ThemeId => value === "system" || themeIds.some(id => id === value);
export const resolvePalette = (theme: ThemeId, system: PaletteMode): PaletteId => theme === "system" ? system : theme;
export const accentNames = ["Blue","Green","Pink","Orange","Purple","Red","Slate","Yellow"] as const;
const dayAccents = ["#45bce7","#52b440","#d46c99","#df8a49","#9978c8","#c55245","#687b98","#dea922"] as const;
const nightAccents = ["#58bfe8","#466f42","#aa6084","#a46d3c","#917bbd","#ab5149","#697b97","#9b834b"] as const;
const tintedAccents = ["#60a8e7","#4e9c57","#ca7896","#cc925c","#a58ed2","#d27570","#7b8799","#cbac67"] as const;
interface SourcePalette {
  mode:PaletteMode; label:string; surface:string; text:string; muted:string; selected:string; canvas:string;
  incoming:string; outgoing:string; incomingInk:string; outgoingInk:string; incomingDate:string; outgoingDate:string; accent:string;
}
export const namedPalettes = {
  day:{mode:"light",label:"Day",surface:"#ffffff",text:"#000000",muted:"#999999",selected:"#f1f1f1",canvas:"#9bbe8f",incoming:"#ffffff",outgoing:"#effdde",incomingInk:"#000000",outgoingInk:"#000000",incomingDate:"#a0acb6",outgoingDate:"#6db566",accent:"#40a7e3"},
  day_blue:{mode:"light",label:"Day Blue",surface:"#ffffff",text:"#000000",muted:"#999999",selected:"#f1f1f1",canvas:"#74b4e0",incoming:"#ffffff",outgoing:"#def1fd",incomingInk:"#000000",outgoingInk:"#000000",incomingDate:"#a0acb6",outgoingDate:"#86a8c2",accent:"#40a7e3"},
  sakura:{mode:"light",label:"Sakura",surface:"#fff8fb",text:"#2b1a22",muted:"#94798a",selected:"#fbe9f0",canvas:"#f3cddc",incoming:"#ffffff",outgoing:"#ffe1ec",incomingInk:"#2b1a22",outgoingInk:"#2b1a22",incomingDate:"#a88a98",outgoingDate:"#b8577e",accent:"#e0457b"},
  sunrise:{mode:"light",label:"Sunrise",surface:"#fffaf3",text:"#2d2012",muted:"#978470",selected:"#fbeedb",canvas:"#f2cf9f",incoming:"#ffffff",outgoing:"#ffe8c7",incomingInk:"#2d2012",outgoingInk:"#2d2012",incomingDate:"#a8957f",outgoingDate:"#a8691e",accent:"#e8830c"},
  lavender:{mode:"light",label:"Lavender",surface:"#faf8ff",text:"#1f1830",muted:"#857b9e",selected:"#efeafb",canvas:"#cfc0ee",incoming:"#ffffff",outgoing:"#e7ddff",incomingInk:"#1f1830",outgoingInk:"#1f1830",incomingDate:"#9890ae",outgoingDate:"#7b5fc2",accent:"#7b52dc"},
  night:{mode:"dark",label:"Night",surface:"#17212b",text:"#f5f5f5",muted:"#708499",selected:"#232e3c",canvas:"#0e1621",incoming:"#182533",outgoing:"#2b5278",incomingInk:"#f5f5f5",outgoingInk:"#e4ecf2",incomingDate:"#6d7f8f",outgoingDate:"#7da8d3",accent:"#5288c1"},
  night_green:{mode:"dark",label:"Night Green",surface:"#282e33",text:"#f5f5f5",muted:"#82868a",selected:"#313b43",canvas:"#18191d",incoming:"#33393f",outgoing:"#2a2f33",incomingInk:"#f5f5f5",outgoingInk:"#e4ecf2",incomingDate:"#828d94",outgoingDate:"#737f87",accent:"#3fc1b0"},
  midnight_violet:{mode:"dark",label:"Midnight Violet",surface:"#1b1726",text:"#ece8f5",muted:"#8f86a8",selected:"#262036",canvas:"#120f1c",incoming:"#241e33",outgoing:"#4b3a7d",incomingInk:"#ece8f5",outgoingInk:"#f1ecff",incomingDate:"#837c9b",outgoingDate:"#b3a2e6",accent:"#9b7bff"},
  deep_forest:{mode:"dark",label:"Deep Forest",surface:"#151d19",text:"#e6efe9",muted:"#7c9086",selected:"#1f2a24",canvas:"#0e1512",incoming:"#1c2822",outgoing:"#285a42",incomingInk:"#e6efe9",outgoingInk:"#eaf6ef",incomingDate:"#728a7e",outgoingDate:"#8cc6a8",accent:"#45b882"},
  ocean:{mode:"dark",label:"Ocean",surface:"#0f1c25",text:"#e3eef5",muted:"#7792a3",selected:"#182a36",canvas:"#09131a",incoming:"#152631",outgoing:"#145877",incomingInk:"#e3eef5",outgoingInk:"#eaf6fc",incomingDate:"#6f8b9c",outgoingDate:"#86c6e3",accent:"#38b6f0"},
  rose_night:{mode:"dark",label:"Rosé Night",surface:"#1e1519",text:"#f3e6ec",muted:"#9c8490",selected:"#2a1e24",canvas:"#150e11",incoming:"#281c22",outgoing:"#662a45",incomingInk:"#f3e6ec",outgoingInk:"#fdeef4",incomingDate:"#937d88",outgoingDate:"#e09fbd",accent:"#f06aa9"},
  amoled:{mode:"dark",label:"AMOLED",surface:"#000000",text:"#f2f2f2",muted:"#8a8a8a",selected:"#141414",canvas:"#000000",incoming:"#161616",outgoing:"#1f4270",incomingInk:"#f2f2f2",outgoingInk:"#f2f6fb",incomingDate:"#7f7f7f",outgoingDate:"#93b4da",accent:"#5ea8ff"},
} as const satisfies Record<Exclude<PaletteId,"dark"|"light">,SourcePalette>;
export type NamedPaletteId = keyof typeof namedPalettes;
export const namedPaletteIds = themeIds.filter((id):id is NamedPaletteId=>id!=="dark"&&id!=="light");
export const paletteMode = (id:PaletteId):PaletteMode => id==="dark"||id==="light"?id:namedPalettes[id].mode;
export const paletteAccent = (id:PaletteId) => id==="dark"||id==="light"?"#9dd6c4":namedPalettes[id].accent;
export const accentPresets = (id:PaletteId):readonly string[] => paletteMode(id)==="light"?dayAccents:id==="dark"||id==="night"?nightAccents:tintedAccents;
