# Contact Hub UI

Sticker sending is available from the selected conversation's composer. Read the
sticker observations explicitly, then confirm the sticker and captured destination
(and reply, when selected). Account tools remain browsing only.

A receipt describes one immutable attempt. **Check sticker status** only reads its
original journal identity; it never sends again. Unknown or missing evidence does
not prove that nothing was sent. Text, reply, file and caption drafts stay intact.
No provisional message is inserted into History. Up to16 unresolved attempts remain
available for their original status checks when another sticker is explicitly sent.
They are never evicted to make room for a new send; known terminal history is bounded
separately. These UI handles do not promise recovery after a process restart.

Browser fixture images and send journals are synthetic UI checks. Native transport,
original ownership, durable commits and actual cancellation/drain are separate
cloud gates.

**Sticker packs** reads installed ordinary pack observations explicitly. Opening a
listed pack uses its original opaque receipt; detail metadata stays independent of
the earlier list. Local Show more reveals32 additional observed rows without a
native query. A single static image loads only on request. From the composer,
**Choose from sticker packs** captures the same destination/reply and uses the
existing separate send confirmation. Pack rows have no favorite or install action.

**Past sticker attempts** reads cached historical journal pages, including while
an account is offline or disabled. Each explicit **Older saved attempts** replaces
the visible page (up to32 rows); **Refresh saved attempts** starts a new high-water
snapshot. Saved states do not claim that a worker is running. This view exposes no
resend, message jump or recovered sending permission and does not replace the
current composer's original receipt handles. No read occurs merely by opening,
scrolling, focusing or switching locale.

**Associated pack** on an explicitly read Recent/Favorites row opens a selected
view. **Read selected pack** performs the separate guarded lookup. An unavailable
association stays unavailable; no numeric ID, link or similar title supplies a
replacement. Fresh known installation state and a separate management proof may
offer **Install this pack** or **Remove this pack**.

Every change requires its own immutable confirmation. Installing may cause Telegram
to archive older packs; this view does not identify affected packs. Success confirms
only the requested target state. Unknown outcomes have no Retry. Existing metadata
becomes read-only on admission; current observations require an explicit fresh read.
Favorite, management and send calls share a per-account negative UI write lane while
their client promises remain pending. The backend independently guards actual native
work after an early send receipt. Original unknown send checks and drafts are retained.

**Search packs** submits the exact transient query only when explicitly requested.
Typing, source selection, focus, local paging and locale changes perform no read.
Search results stay distinct from installed observations; local Show more adds32
observed rows without claiming a total or issuing native pagination. Opening a
result uses its original query-bound pack receipt and a separate full detail read.
Preview, management and composer sending then use their independent existing proofs.
A changed query/source invalidates old actions and late replies, even after A→B→A;
management or favorite admission requires a fresh explicit search before new actions.

ADR0069 creation sources add an account-scoped **New group** form, explicit contact
choice, and a separate immutable confirmation dialog. Creation requires the live
API1.9 inventory and all four capabilities; older peers stay unavailable. Both
transports use the same exact closed decoder. Only the normalized internal settled
refusal is classified as not created; every other admitted creation failure is
unknown and nonretryable. Creation receipts occupy the existing combined64 group
history, with no fabricated preexisting Thread. Every acknowledged Open, including
the first navigation, calls the pure `openCreatedGroup` check before normal routing.
Open failure preserves acknowledgement.

`tests/group-create.test.ts` and `tests/browser/groupCreateChecks.mjs` contain
synthetic acceptance sources. The browser flow reserves exactly six first captures:
`group-create-FIRST-RUdesktop-form/review`, `group-create-FIRST-ENdesktop-review`,
`group-create-FIRST-RU375-review`, and `group-create-FIRST-EN375-form/review` (PNG).
These sources require the coherent cloud gate and visual inspection; source checks
alone do not establish TypeScript, runtime, browser, real-account or verified-count
support. No durable receipt recovery after a cold restart is promised.
