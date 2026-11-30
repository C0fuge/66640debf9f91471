import type { ReactNode } from "react";
import type { StickerChoice,StickerSendTarget } from "../../core";
import { useLocale } from "../../i18n";
export function ObservedSticker({item}:{item:StickerChoice}){
  const {t,formatNumber}=useLocale();return <>
    <h3 dir="auto">{item.emoji===null?t("Sticker without an emoji label"):item.emoji}</h3>
    <p>{t(item.format==="static"?"Static sticker":item.format==="animated"?"Animated sticker":"Video sticker")}
      {item.width!==null&&<> · {t("{width} px wide",{width:formatNumber(item.width)})}</>}
      {item.height!==null&&<> · {t("{height} px tall",{height:formatNumber(item.height)})}</>}
    </p>
  </>;
}
export interface StickerSendPanel {target:StickerSendTarget;available:boolean;busy:boolean;content:ReactNode;invalidate:()=>void;
  choose:(item:StickerChoice,context:string,current:()=>boolean,previous:()=>void)=>void}
