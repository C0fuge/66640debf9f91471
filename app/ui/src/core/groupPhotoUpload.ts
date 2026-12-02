import type { CoreClient,GroupPhotoUploadView,PhotoSelection,PhotoSelectionChunk,ThreadKey } from "./index";
import { photoLabel,validPhotoThread } from "./groupPhoto";
const object=(v:unknown):v is Record<string,unknown>=>v!==null&&typeof v==="object"&&!Array.isArray(v);
const exact=(v:unknown,keys:readonly string[]):v is Record<string,unknown>=>object(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const bounded=(v:unknown,max:number)=>{try{return new TextEncoder().encode(JSON.stringify(v)).length<=max;}catch{return false;}};
export const photoToken=(v:unknown):v is string=>typeof v==="string"&&/^[a-f0-9]{32}$/.test(v);
const requestKey=(v:unknown):v is string=>typeof v==="string"&&/^[A-Za-z0-9_-]{1,128}$/.test(v);
const integer=(v:unknown,min:number,max:number):v is number=>Number.isSafeInteger(v)&&Number(v)>=min&&Number(v)<=max;
const sameThread=(v:unknown,t:ThreadKey)=>validPhotoThread(v)&&v.accountId===t.accountId&&v.chatId===t.chatId;
export const photoName=(v:unknown):v is string=>photoLabel(v)&&new TextEncoder().encode(v).length<=255&&!/[\\/]/.test(v)&&v!=="."&&v!=="..";
function image(v:Record<string,unknown>){return integer(v.size,1,1048576)&&integer(v.width,160,1024)&&v.width===v.height;}
export const photoUploadMethods=["startGroupPhotoSelection","getGroupPhotoSelection","cancelGroupPhotoSelection","discardGroupPhotoSelection","readGroupPhotoSelection","previewGroupPhotoUpload","uploadGroupPhoto"] as const;
export type PhotoUploadMethod=typeof photoUploadMethods[number];
// Only adapter-created functions carry this identity. Merely adding similarly
// named functions to a client is insufficient to enable upload controls.
const wrappers=new Map<PhotoUploadMethod,WeakMap<object,object>>(photoUploadMethods.map(name=>[name,new WeakMap<object,object>()]));
export function registerPhotoWrapper(name:PhotoUploadMethod,method:object,owner:object){wrappers.get(name)!.set(method,owner);}
export function genuinePhotoWrappers(client:CoreClient){const owner=wrappers.get(photoUploadMethods[0])!.get(client[photoUploadMethods[0]]);return !!owner&&photoUploadMethods.every(name=>typeof client[name]==="function"&&wrappers.get(name)!.get(client[name])===owner);}
export function exactPhotoUploadCapability(v:unknown){return exact(v,["source","image","max_bytes"])&&v.source==="host_bytes_v1"&&v.image==="png_rgb8_square_v1"&&v.max_bytes===1048576;}
export function validPhotoUploadParams(name:PhotoUploadMethod,v:unknown):boolean{
 const keys=name==="startGroupPhotoSelection"||name==="getGroupPhotoSelection"?["thread","requestKey"]:name==="readGroupPhotoSelection"?["thread","selection","offset","length"]:name==="uploadGroupPhoto"?["thread","selection","context"]:["thread","selection"];
 if(!exact(v,keys)||!validPhotoThread(v.thread))return false;
 if(name==="startGroupPhotoSelection"||name==="getGroupPhotoSelection")return requestKey(v.requestKey);
 if(!photoToken(v.selection)||name==="uploadGroupPhoto"&&!photoToken(v.context))return false;
 return name!=="readGroupPhotoSelection"||integer(v.offset,0,1048576)&&integer(v.length,1,65536)&&v.offset+v.length<=1048576;
}
export function validPhotoSelection(v:unknown,thread:ThreadKey,selection?:string):v is PhotoSelection{
 if(!exact(v,["selection","thread","state","name","size","width","height","error"])||!bounded(v,65536)||!photoToken(v.selection)||selection!==undefined&&v.selection!==selection||!sameThread(v.thread,thread)
 ||!["choosing","copying","ready","cancelled","failed","claimed","consumed"].includes(v.state as string)||!(v.name===null||photoName(v.name))||!(v.error===null||typeof v.error==="string"&&/^[A-Za-z0-9_]{1,64}$/.test(v.error)))return false;
 const absent=v.size===null&&v.width===null&&v.height===null;
 if(!absent&&!image(v))return false;
 if(v.state==="ready"||v.state==="claimed"||v.state==="consumed")return photoName(v.name)&&image(v)&&v.error===null;
 return v.state!=="choosing"||absent;
}
export function validPhotoUploadView(v:unknown,thread:ThreadKey,selection:string):v is GroupPhotoUploadView{
 return exact(v,["thread","selection","context","title","kind","current","operation","name","size","width","height"])&&bounded(v,131072)&&sameThread(v.thread,thread)&&v.selection===selection&&photoToken(v.selection)&&photoToken(v.context)&&v.context!==selection&&photoLabel(v.title)&&v.title!==thread.chatId&&v.kind==="supergroup"&&((v.current==="present"&&v.operation==="replace")||(v.current==="absent"&&v.operation==="set"))&&photoName(v.name)&&image(v);
}
export function decodePhotoBase64(v:unknown):Uint8Array|null{
 if(typeof v!=="string"||v.length>87384||v.length%4!==0||!/^[A-Za-z0-9+/]*={0,2}$/.test(v))return null;
 try{const raw=atob(v);if(btoa(raw)!==v)return null;return Uint8Array.from(raw,c=>c.charCodeAt(0));}catch{return null;}
}
export function validPhotoChunk(v:unknown,selection:string,offset:number,length:number):v is PhotoSelectionChunk{
 if(!exact(v,["selection","offset","total","bytesBase64","eof"])||!bounded(v,131072)||v.selection!==selection||!photoToken(v.selection)||v.offset!==offset||!integer(v.total,1,1048576)||!integer(offset,0,1048576)||!integer(length,1,65536)||offset+length>v.total||v.eof!==(offset+length===v.total))return false;
 return decodePhotoBase64(v.bytesBase64)?.length===length;
}

export function validPhotoUploadFailure(v:unknown):v is {version:1;phase:"before_remote"|"upload_only";finalDispatched:false;retrySafe:false}{
 return exact(v,["version","phase","finalDispatched","retrySafe"])&&v.version===1&&(v.phase==="before_remote"||v.phase==="upload_only")&&v.finalDispatched===false&&v.retrySafe===false;
}
