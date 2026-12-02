import type { GroupPhotoView,ThreadKey } from "./index";

const object=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);
const exact=(value:unknown,keys:readonly string[]):value is Record<string,unknown>=>object(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const text=(value:unknown,max:number):value is string=>typeof value==="string"&&!/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/u.test(value)&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value)&&new TextEncoder().encode(value).length<=max;
export const photoLabel=(value:unknown):value is string=>text(value,32*1024)&&value.trim().length>0;
const peer=(value:unknown):value is string=>text(value,256)&&value.length>0&&!value.startsWith("local:");
export function validPhotoThread(value:unknown):value is ThreadKey{return exact(value,["accountId","chatId","topicId"])&&peer(value.accountId)&&peer(value.chatId)&&value.topicId===null;}
export function validPhotoParams(value:unknown,remove:boolean):boolean{return exact(value,remove?["thread","context"]:["thread"])&&validPhotoThread(value.thread)&&(!remove||text(value.context,4096)&&value.context.length>0);}
// Required nulls are evidence, not optional fields or cached-value defaults.
export function validGroupPhoto(value:unknown,thread:ThreadKey):value is GroupPhotoView{
  if(!validPhotoThread(thread)||!exact(value,["thread","context","title","kind","state","canRemove"])||!validPhotoThread(value.thread)||value.thread.accountId!==thread.accountId||value.thread.chatId!==thread.chatId
    ||!(value.context===null||text(value.context,4096)&&value.context.length>0)||!(value.title===null||text(value.title,32*1024))||!(value.kind===null||value.kind==="supergroup")
    ||!["present","absent","unavailable"].includes(value.state as string)||typeof value.canRemove!=="boolean")return false;
  try{if(new TextEncoder().encode(JSON.stringify(value)).length>128*1024)return false;}catch{return false;}
  if(value.canRemove)return value.state==="present"&&value.kind==="supergroup"&&photoLabel(value.title)&&value.title!==thread.chatId&&value.context!==null;
  return value.context===null&&(value.kind!==null||value.state==="unavailable"&&value.title===null);
}
