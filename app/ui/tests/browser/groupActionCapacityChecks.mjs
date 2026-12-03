import assert from 'node:assert/strict';

export async function fillGroupActionCapacity(page){
 const {before,full}=await page.evaluate(()=>{
  const before=window.actionFixture.memberAdminHistory();
  window.actionFixture.memberAdminCapacity(true);
  return {before,full:window.actionFixture.memberAdminHistory()};
 });
 // Seeding evicts settled entries only. Earlier scenarios' pending/unknown
 // attempts (including clearHistory) remain in the same bounded ledger.
 const protectedHistory=before.filter(receipt=>['pending','unknown'].includes(receipt.phase));
 const protectedIds=new Set(protectedHistory.map(receipt=>receipt.id));
 const seededFields=['title','slowMode','inviteLink','permissions','memberInvite','memberBan','memberAdmin','joinRequest','creation','photo'];
 assert.equal(full.length,64,'capacity fixture fills the shared ledger');
 assert.equal(new Set(full.map(receipt=>receipt.id)).size,64,'every receipt retains a distinct identity');
 assert.equal(full.every(receipt=>['pending','unknown'].includes(receipt.phase)),true,'only unresolved attempts block capacity');
 assert.deepEqual(full.filter(receipt=>protectedIds.has(receipt.id)),protectedHistory,'capacity seeding preserves every earlier unresolved attempt');
 assert.deepEqual([...new Set(full.map(receipt=>receipt.field))].sort(),[...new Set([...seededFields,...protectedHistory.map(receipt=>receipt.field)])].sort(),'capacity covers the seeded families and earlier unresolved families');
 return full;
}
