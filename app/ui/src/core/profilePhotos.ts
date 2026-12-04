import type { CachedMediaDescriptor,ProfilePhotoView } from "./index";
import { validCachedMedia,cachedMediaToken } from "./mediaSource";
const object=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);
const closed=(value:unknown,keys:readonly string[]):value is Record<string,unknown>=>object(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
export const photoContext=(value:unknown):value is string=>cachedMediaToken(value);
export function photoUserId(value:unknown):value is string{return typeof value==="string"&&/^[1-9]\d{0,18}$/.test(value)&&BigInt(value)<=9223372036854775807n;}
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
export function validProfilePhotoParams(value:unknown):value is {accountId:string;photoContext:string}{
  return closed(value,["accountId","photoContext"])&&typeof value.accountId==="string"&&value.accountId.length>0&&unicode(value.accountId)&&new TextEncoder().encode(value.accountId).length<=256&&photoContext(value.photoContext);
}
export function validProfilePhotoDescriptor(value:unknown):value is CachedMediaDescriptor{
  return closed(value,["sessionId","kind","mime","byteLength"])&&validCachedMedia(value)&&value.kind==="image"&&BigInt(value.byteLength)<=2097152n;
}
export function validProfilePhoto(value:unknown,accountId:string,userId?:string):value is ProfilePhotoView{
  return closed(value,["accountId","userId","descriptor"])&&value.accountId===accountId&&photoUserId(value.userId)&&(userId===undefined||value.userId===userId)
    &&(value.descriptor===null||validProfilePhotoDescriptor(value.descriptor));
}
// Even a malformed or foreign read reply can have allocated this exact opaque
// session. It grants cleanup of that token only, never image adoption.
export function profilePhotoSession(value:unknown):string|null{
  return object(value)&&object(value.descriptor)&&cachedMediaToken(value.descriptor.sessionId)?value.descriptor.sessionId:null;
}
