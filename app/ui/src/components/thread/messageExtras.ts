import type { BotButtonView,CoreClient,InlineCallbackButton,Message,MessageReadersView,MessageTranscriptionView,MessageTranslationView,ReplyOwnerContext,ReplySelection,ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { senderSelection } from "../profiles/profileRead";
import { discoveryWork } from "./discoveryReads";
import { failureText } from "./shared";

export type MessageExtraKind="readers"|"translation"|"transcription"|"botButton";
export interface MessageExtraTarget {kind:MessageExtraKind;thread:ThreadKey;selection:ReplySelection;fingerprint:string;button?:InlineCallbackButton}
const bytes=(value:string)=>new TextEncoder().encode(value).length;
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const text=(value:unknown,limit:number):value is string=>typeof value==="string"&&value.length<=limit&&unicode(value)&&bytes(value)<=limit;
const bounded=(value:unknown)=>{try{return bytes(JSON.stringify(value))<=1024*1024;}catch{return false;}};
const userId=(value:unknown):value is string=>typeof value==="string"&&/^[1-9]\d{0,18}$/.test(value)&&BigInt(value)<=9223372036854775807n;
const millis=(value:unknown)=>typeof value==="string"&&/^(0|-[1-9]\d{0,18}|[1-9]\d{0,18})$/.test(value)&&BigInt(value)>=-9223372036854775808n&&BigInt(value)<=9223372036854775807n;
export const translationLanguage=(value:string)=>/^[a-z]{2}$/.test(value);
function source(value:Record<string,unknown>,thread:ThreadKey,selection:ReplySelection){
  const actual=value.source;return isObject(actual)&&actual.accountId===thread.accountId&&actual.chatId===thread.chatId&&actual.topicId===thread.topicId&&value.sourceMessageId===selection.messageId;
}
export function callbackButtons(message:Message):InlineCallbackButton[]{
  if(!Array.isArray(message.inlineButtons)||message.inlineButtons.length>128)return [];
  return message.inlineButtons.filter(button=>isObject(button)&&Number.isInteger(button.row)&&button.row>=0&&button.row<16
    &&Number.isInteger(button.column)&&button.column>=0&&button.column<8&&text(button.label,256)&&button.label.length>0
    &&typeof button.revision==="string"&&/^[a-f0-9]{64}$/.test(button.revision));
}
function safeBotLink(value:unknown):value is string{
  if(!text(value,4096)||/[\s\u0000-\u0020]/u.test(value))return false;
  try{const url=new URL(value);return (url.protocol==="https:"||url.protocol==="http:")&&!!url.hostname&&!url.username&&!url.password;}
  catch{return false;}
}
export function messageExtraTarget(kind:MessageExtraKind,thread:ThreadKey,message:Message,owner:ReplyOwnerContext|null,button?:InlineCallbackButton):MessageExtraTarget|null{
  const selection=senderSelection(thread,message,owner);
  if(!selection||!["in","out"].includes(message.direction)||kind==="translation"&&(!message.text||!text(message.text,256*1024)))return null;
  if(kind==="transcription"&&message.mediaKind!=="voice")return null;
  if(kind==="botButton"&&(!button||!callbackButtons(message).some(candidate=>candidate.row===button.row&&candidate.column===button.column
    &&candidate.revision===button.revision&&candidate.label===button.label)))return null;
  return {kind,thread:structuredClone(thread),selection:structuredClone(selection),fingerprint:JSON.stringify([
    message.rowKey,message.messageId,message.topicId,message.sentAt,message.direction,message.deleted,
    ...(kind==="translation"?[message.text,message.entities]:[]),
    ...(kind==="transcription"?[message.mediaKind]:[]),
    ...(kind==="botButton"?[button]:[]),
  ]),...(button?{button:structuredClone(button)}:{})};
}
export function validMessageReaders(value:unknown,thread:ThreadKey,selection:ReplySelection):value is MessageReadersView{
  if(!isObject(value)||!source(value,thread,selection)||!Array.isArray(value.users)||value.users.length>4096||!bounded(value))return false;
  const seen=new Set<string>();return value.users.every(row=>{
    if(!isObject(row)||!userId(row.userId)||seen.has(row.userId)||!(row.name===null||text(row.name,256*1024))||!(row.at===null||millis(row.at)))return false;
    seen.add(row.userId);return true;
  });
}
const styles=new Set(["bold","italic","underline","strike","spoiler","code","pre","blockquote","url","text_url","mention","mention_name","hashtag","cashtag","bot_command","email","phone","custom_emoji","bank_card"]);
function boundary(body:string,at:number){return at>=0&&at<=body.length&&!(at>0&&at<body.length&&/[\uD800-\uDBFF]/.test(body[at-1])&&/[\uDC00-\uDFFF]/.test(body[at]));}
export function validMessageTranslation(value:unknown,thread:ThreadKey,selection:ReplySelection,language:string):value is MessageTranslationView{
  if(!translationLanguage(language)||!isObject(value)||!source(value,thread,selection)||value.toLanguage!==language
    ||!text(value.text,256*1024)||!(value.fromLanguage===null||text(value.fromLanguage,128)&&/^[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$/.test(value.fromLanguage))
    ||!Array.isArray(value.entities)||value.entities.length>1024||!bounded(value))return false;
  const body=value.text;if(!value.entities.every(span=>isObject(span)&&typeof span.type==="string"&&styles.has(span.type)
    &&Number.isSafeInteger(span.offset)&&Number.isSafeInteger(span.length)&&Number(span.offset)>=0&&Number(span.length)>0
    &&boundary(body,Number(span.offset))&&boundary(body,Number(span.offset)+Number(span.length))
    &&[span.url,span.language].every(value=>value===undefined||text(value,4096))
    &&[span.userId,span.customEmojiId].every(value=>value===undefined||userId(value))
    &&(span.collapsed===undefined||typeof span.collapsed==="boolean")))return false;
  // Match RichText's stable nesting/depth admission. Its plain-text fallback is
  // unsafe for a result containing a spoiler, so refuse the whole observation.
  const ends:number[]=[];
  for(const span of [...value.entities].sort((a,b)=>Number(a.offset)-Number(b.offset)||Number(b.length)-Number(a.length))){
    const offset=Number(span.offset),end=offset+Number(span.length);
    while(ends.length&&offset>=ends[ends.length-1])ends.pop();
    if(ends.length&&end>ends[ends.length-1]||ends.length>=48)return false;
    ends.push(end);
  }
  return true;
}
export function messageExtrasRead(client:CoreClient,input:MessageExtraTarget){
  const target=structuredClone(input),{thread,selection,kind}=target,work=discoveryWork(client);
  let epoch=0,generation=0,shown=32,readers:MessageReadersView|null=null,translation:MessageTranslationView|null=null,transcription:MessageTranscriptionView|null=null,botAnswer:BotButtonView|null=null,attempted=false,notice="";
  function invalidate(reason="The message source changed. Close and open this read again."){++epoch;++generation;readers=null;translation=null;transcription=null;botAnswer=null;shown=32;notice=reason;}
  return {snapshot:()=>({readers,translation,transcription,botAnswer,attempted,shown,generation,notice,busy:work.busy(kind,thread.accountId)}),
    invalidate,
    more(){if(readers)shown=Math.min(readers.users.length,shown+32);},
    async read(language=""){
      if(work.busy(kind,thread.accountId)||kind==="botButton"&&attempted)return;
      invalidate("");const current=epoch;
      if(kind==="translation"&&!translationLanguage(language)){notice="Enter an exact lowercase two-letter language code.";return;}
      try{
        if(kind==="readers"){
          const result=await work.run(kind,thread.accountId,()=>current===epoch,()=>client.listMessageReaders({thread,selection}));
          if(current!==epoch||result===null)return;if(!validMessageReaders(result,thread,selection))throw {code:"internal"};readers=result;
        }else if(kind==="translation"){
          const result=await work.run(kind,thread.accountId,()=>current===epoch,()=>client.translateMessage({thread,selection,toLanguage:language}));
          if(current!==epoch||result===null)return;if(!validMessageTranslation(result,thread,selection,language))throw {code:"internal"};translation=result;
        }else if(kind==="transcription"){
          const transcribe=client.transcribeMessage;
          if(!transcribe)throw {code:"unsupported"};
          const result=await work.run(kind,thread.accountId,()=>current===epoch,()=>transcribe.call(client,{thread,selection}));
          if(current!==epoch||result===null)return;
          if(!isObject(result)||!source(result,thread,selection)||!text(result.text,256*1024)||typeof result.pending!=="boolean")throw {code:"internal"};
          transcription=result;
        }else{
          const press=client.pressBotButton;
          if(!press||!target.button)throw {code:"unsupported"};
          const {row,column,revision}=target.button;
          attempted=true;
          const result=await work.run(kind,thread.accountId,()=>current===epoch,()=>press.call(client,{thread,selection,button:{row,column,revision}}));
          if(current!==epoch||result===null)return;
          if(!isObject(result)||!source(result,thread,selection)||!(result.text===null||text(result.text,4096))
            ||!(result.url===null||safeBotLink(result.url)))throw {code:"internal"};
          botAnswer=result;
        }
      }catch(cause){if(current===epoch)notice=kind==="botButton"&&isObject(cause)&&cause.outcomeUnknown===true
        ?"The bot may have received this press.":failureText(cause);}
    },
  };
}
