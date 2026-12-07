import {useEffect,useLayoutEffect,useRef,useState} from 'react';
import type {CoreClient,PaidReactionReview,ThreadKey} from '../../core';
import {paidCount,starAmount,validPaidReview,validPaidReceipt} from '../../core/paidReactions';
import {outcomeUnknown} from './actions';
import {useLocale} from '../../i18n';

// A quote is single-use, exact-target, exact-input authority. Nothing is retried.
export function PaidReactionControls({client,thread,messageId,available}:{client:CoreClient;thread:ThreadKey;messageId:string;available:boolean}){
 const {t,renderNotice}=useLocale();
 const [count,setCount]=useState(''),[identity,setIdentity]=useState(''),[review,setReview]=useState<PaidReactionReview|null>(null),[busy,setBusy]=useState(false),[notice,setNotice]=useState(''),[balance,setBalance]=useState<string|null>(null),[blocked,setBlocked]=useState(false);
 const anonymous=identity==='anonymous';
 const live=useRef(available),epoch=useRef(0),working=useRef(false),mounted=useRef(true);
 useLayoutEffect(()=>{live.current=available;if(!available){epoch.current++;setReview(null);setBalance(null);}},[available]);
 useEffect(()=>{mounted.current=true;return()=>{mounted.current=false;epoch.current++;};},[]);
 useEffect(()=>{if(!review)return;const timer=setTimeout(()=>{epoch.current++;setReview(null);setNotice('The cost confirmation expired. Review the cost again.');},Math.max(0,Number(review.expiresAt)-Date.now()));return()=>clearTimeout(timer);},[review]);
 function change(){epoch.current++;setReview(null);setBalance(null);}
 async function run(kind:'balance'|'review'|'send'){
  if(working.current||!live.current||blocked)return;
  if(kind!=='balance'&&(!paidCount(count)||!identity))return;
  const proof=review;
  if(kind==='send'&&(!proof||proof.count!==count||proof.anonymous!==anonymous||BigInt(proof.expiresAt)<=BigInt(Date.now())))return;
  const generation=++epoch.current;working.current=true;setBusy(true);setReview(null);setNotice('');
  const current=()=>mounted.current&&generation===epoch.current&&live.current;
  try{
   if(kind==='balance'){
    const result=await client.getPaidReactionBalance!({thread:{...thread},messageId});
    if(!starAmount(result.balance)||result.currency!=='XTR')throw Error();
    if(current())setBalance(result.balance);
   }else if(kind==='review'){
    const result=await client.refreshMessagePaidReaction!({thread:{...thread},messageId,count,anonymous});
    if(!validPaidReview(result,count,anonymous))throw Error();
    if(current()){setReview(result);setBalance(result.balance);}
   }else{
    // Invalidate the observed balance before admission; subtraction is never inferred.
    setBalance(null);
    const result=await client.sendMessagePaidReaction!({thread:{...thread},messageId,sessionId:proof!.sessionId,confirmationToken:proof!.confirmationToken,count,anonymous});
    if(!validPaidReceipt(result,count,anonymous))throw Error();
    if(current())setNotice('Telegram confirmed the paid reaction. Refresh the balance explicitly for its current value.');
   }
  }catch(cause){if(current()){
    if(kind==='send'||outcomeUnknown(cause)){
      // Even a malformed or lost reply cannot enable a second payment from this panel.
      setBlocked(true);setNotice('The payment outcome could not be established here. Do not retry. Check the message and account in Telegram.');
    }else setNotice('Could not obtain a current paid reaction view. No payment was sent.');
  }}finally{working.current=false;if(mounted.current)setBusy(false);}
 }
 return <section className="paid-reaction-controls" aria-label={t('Paid reactions')}>
  <h3>{t('Paid reactions')}</h3>
  <p>{t('Account')}: <bdi>{thread.accountId}</bdi> · {t('Message')}: <bdi>{messageId}</bdi></p>
  <p>{t('Channel')}: <bdi>{thread.chatId}</bdi></p>
  <fieldset disabled={!available||busy||blocked}>
   <label>{t('Star count')}<input inputMode="numeric" value={count} maxLength={10} onChange={event=>{change();setCount(event.target.value);}} /></label>
   <label>{t('Reaction identity')}<select value={identity} onChange={event=>{change();setIdentity(event.target.value);}}><option value="">{t('Choose identity explicitly')}</option><option value="visible">{t('Visible identity')}</option><option value="anonymous">{t('Anonymous')}</option></select></label>
   <button type="button" onClick={()=>void run('balance')}>{t('Refresh Stars balance')}</button>
   <button type="button" disabled={!paidCount(count)||!identity} onClick={()=>void run('review')}>{t('Review exact cost')}</button>
  </fieldset>
  {balance!==null&&<p>{t('Reported balance')}: {balance} XTR</p>}
  {review&&<section aria-label={t('Paid reaction cost confirmation')}>
   <p>{t('Confirm spending')} {review.cost} XTR · {review.count} {t('Stars')} · {t(review.anonymous?'Anonymous':'Visible identity')}</p>
   <p>{t('This payment applies only to the account, channel and post shown above.')}</p>
   <button type="button" disabled={!available||busy||blocked} onClick={()=>void run('send')}>{t('Confirm payment')}</button>
   <button type="button" onClick={()=>setReview(null)}>{t('Cancel payment')}</button>
  </section>}
  {notice&&<p role="status">{renderNotice(notice)}</p>}
 </section>;
}
