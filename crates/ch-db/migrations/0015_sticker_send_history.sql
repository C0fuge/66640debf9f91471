-- Ordinary secondary keys retain rowid as their final tie-breaker.
CREATE INDEX ix_sticker_send_account ON sticker_send(account_id);
