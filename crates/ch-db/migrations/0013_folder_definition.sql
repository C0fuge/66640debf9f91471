-- Additive folder representation. Existing rowids, uniqueness and all explicit
-- membership sources remain untouched. Unknown sharing is never known false.
ALTER TABLE folder ADD COLUMN kind TEXT NOT NULL DEFAULT 'custom';
ALTER TABLE folder ADD COLUMN matching TEXT NOT NULL DEFAULT 'generic';
ALTER TABLE folder ADD COLUMN share_known INTEGER NOT NULL DEFAULT 1 CHECK (share_known IN (0, 1));
