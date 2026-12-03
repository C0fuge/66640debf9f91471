import { validHistoryGeneration } from "./clearHistory";
import type { CachedMediaDescriptor,CachedMediaSource } from "./index";
import { failure,isObject } from "./adapters/client";

export const cachedMediaToken=(value:unknown):value is string=>typeof value==="string"&&/^[a-f0-9]{32}$/.test(value);
const formats={image:new Set(["image/jpeg","image/png","image/webp"]),audio:new Set(["audio/mp4","audio/webm","audio/ogg","audio/mpeg","audio/wav"]),video:new Set(["video/mp4","video/webm"])};
export function validCachedMedia(value:unknown):value is CachedMediaDescriptor{
  if(!isObject(value)||!(Object.keys(value).length===4&&!Object.hasOwn(value,"historyGeneration")||Object.keys(value).length===5&&Object.hasOwn(value,"historyGeneration")&&(value.historyGeneration===null||validHistoryGeneration(value.historyGeneration)))||!cachedMediaToken(value.sessionId)||!(value.kind==="image"||value.kind==="audio"||value.kind==="video")
    ||typeof value.mime!=="string"||!formats[value.kind].has(value.mime)||typeof value.byteLength!=="string"||!(/^[1-9]\d{0,19}$/).test(value.byteLength))return false;
  return BigInt(value.byteLength)<=67108864n;
}
export function validStickerThumbnail(value:unknown):value is CachedMediaDescriptor{
  return validCachedMedia(value)&&value.kind==="image"&&BigInt(value.byteLength)<=2097152n;
}
export function validStickerClip(value:unknown):value is CachedMediaDescriptor{
  return validCachedMedia(value)&&value.kind==="video"&&value.mime==="video/webm"&&BigInt(value.byteLength)<=8388608n;
}
const signature=(descriptor:CachedMediaDescriptor)=>JSON.stringify([descriptor.sessionId,descriptor.kind,descriptor.mime,descriptor.byteLength,descriptor.historyGeneration??null]);
const owned=new WeakMap<object,{signature:string;disposed:boolean;dispose:()=>void}>();
function resource(descriptor:CachedMediaDescriptor,url:string,release:()=>void):CachedMediaSource{
  const state={signature:signature(descriptor),disposed:false,dispose(){if(state.disposed)return;state.disposed=true;release();}};
  const value:CachedMediaSource={url,dispose:state.dispose};
  Object.defineProperty(value,"toJSON",{value(){throw Error("Media resources are adapter-local");}});
  Object.freeze(value);owned.set(value,state);return value;
}
export function validMediaResource(value:unknown,descriptor:CachedMediaDescriptor):value is CachedMediaSource{
  if(!isObject(value)||!validCachedMedia(descriptor))return false;const proof=owned.get(value);return !!proof&&!proof.disposed&&proof.signature===signature(descriptor);
}
// Never invoke a dispose callback supplied by JSON or a structurally similar object.
export function disposeMediaResource(value:unknown){if(isObject(value))owned.get(value)?.dispose();}
export function nativeImageSource(descriptor:CachedMediaDescriptor):CachedMediaSource{
  if(!validCachedMedia(descriptor)||descriptor.kind!=="image")throw failure("unsupported");
  return resource(descriptor,`ch-media://localhost/${descriptor.sessionId}`,()=>{});
}
// Shared trusted factory: native adapter and explicit synthetic fixture adapters.
// Neither accepts any caller-provided URL or callback as resource provenance.
export function blobMediaSource(descriptor:CachedMediaDescriptor,blob:Blob):CachedMediaSource{
  if(!validCachedMedia(descriptor)||!(blob instanceof Blob)||blob.type!==descriptor.mime||blob.size!==Number(descriptor.byteLength))throw failure("unsupported");
  const url=URL.createObjectURL(blob);return resource(descriptor,url,()=>URL.revokeObjectURL(url));
}
export function binaryMediaSource(descriptor:CachedMediaDescriptor,body:unknown):CachedMediaSource{
  if(!validCachedMedia(descriptor)||descriptor.kind==="image")throw failure("unsupported");
  let bytes:Uint8Array<ArrayBuffer>;
  if(body instanceof ArrayBuffer){if(body.byteLength!==Number(descriptor.byteLength))throw failure("unsupported");bytes=new Uint8Array(body);}
  else if(body instanceof Uint8Array){if(body.byteLength!==Number(descriptor.byteLength))throw failure("unsupported");bytes=new Uint8Array(body.byteLength);bytes.set(body);}
  else throw failure("unsupported");
  return blobMediaSource(descriptor,new Blob([bytes],{type:descriptor.mime}));
}
