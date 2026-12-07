import {isReactionSnapshot} from '../components/thread/reactions';
import type { PaidReactionReceipt,PaidReactionReview } from './index';
import { isObject } from './adapters/client';
export const paidCount=(v:unknown):v is string=>typeof v==='string'&&/^[1-9][0-9]{0,9}$/.test(v)&&BigInt(v)<=2147483647n;
export const starAmount=(v:unknown):v is string=>typeof v==='string'&&/^(0|[1-9][0-9]{0,18})$/.test(v)&&BigInt(v)<=9223372036854775807n;
export const paidToken=(v:unknown):v is string=>typeof v==='string'&&v.length>0&&v.length<=256;
export function validPaidReview(v:unknown,count:string,anonymous:boolean):v is PaidReactionReview {
 return isObject(v)&&Object.keys(v).length===8&&paidToken(v.sessionId)&&paidToken(v.confirmationToken)&&typeof v.expiresAt==='string'&&/^[0-9]{1,16}$/.test(v.expiresAt)&&BigInt(v.expiresAt)>BigInt(Date.now())&&v.currency==="XTR"&&starAmount(v.balance)&&starAmount(v.cost)&&v.cost===count&&v.count===count&&v.anonymous===anonymous&&BigInt(v.cost)>0n&&BigInt(v.balance)>=BigInt(v.cost);
}

export function validPaidReceipt(v:unknown,count:string,anonymous:boolean):v is PaidReactionReceipt {
 return isObject(v)&&Object.keys(v).length===2&&isReactionSnapshot(v.snapshot)&&isObject(v.receipt)&&Object.keys(v.receipt).length===3&&v.receipt.count===count&&v.receipt.anonymous===anonymous&&starAmount(v.receipt.myCount)&&BigInt(v.receipt.myCount)>=BigInt(count);
}
