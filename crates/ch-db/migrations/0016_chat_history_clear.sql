-- Per-conversation-incarnation history fence. AUTOINCREMENT prevents an equal
-- replacement row (including reused conversation PK/birth) inheriting authority.
CREATE TABLE conversation_clear_state (
 incarnation INTEGER PRIMARY KEY AUTOINCREMENT,
 conversation_id INTEGER NOT NULL UNIQUE REFERENCES conversation(id) ON DELETE CASCADE,
 watermark INTEGER NOT NULL DEFAULT 0 CHECK(watermark BETWEEN 0 AND 2147483647),
 generation INTEGER NOT NULL DEFAULT 0 CHECK(generation BETWEEN 0 AND 9223372036854775806)
) STRICT;
INSERT INTO conversation_clear_state(conversation_id) SELECT id FROM conversation;
CREATE TRIGGER conversation_clear_birth AFTER INSERT ON conversation
BEGIN INSERT INTO conversation_clear_state(conversation_id) VALUES(NEW.id); END;
CREATE TRIGGER conversation_clear_identity BEFORE UPDATE OF incarnation,conversation_id ON conversation_clear_state
BEGIN SELECT RAISE(ABORT,'History incarnation is immutable'); END;
CREATE TRIGGER conversation_clear_monotone BEFORE UPDATE OF watermark,generation ON conversation_clear_state
WHEN NEW.watermark<OLD.watermark OR NEW.generation<=OLD.generation
BEGIN SELECT RAISE(ABORT,'History clear fence must advance'); END;
-- Defense in depth for every canonical writer, including retained send echoes.
-- Shared ingest silently suppresses covered observations before derived writes;
-- a direct writer instead rolls its whole transaction back.
CREATE TRIGGER message_clear_insert BEFORE INSERT ON message
WHEN NEW.is_scheduled=0 AND NEW.message_id NOT LIKE 'local:%'
 AND EXISTS(SELECT 1 FROM conversation_clear_state s WHERE s.conversation_id=NEW.conversation_id AND s.watermark>0
 AND (NEW.message_id GLOB '*[^0-9]*' OR substr(NEW.message_id,1,1) NOT BETWEEN '1' AND '9'
 OR length(NEW.message_id)>10 OR CAST(NEW.message_id AS INTEGER)>2147483647 OR CAST(NEW.message_id AS INTEGER)<=s.watermark))
BEGIN SELECT RAISE(ABORT,'Message precedes acknowledged history boundary'); END;
CREATE TRIGGER message_clear_update BEFORE UPDATE OF conversation_id,message_id,is_scheduled ON message
WHEN NEW.is_scheduled=0 AND NEW.message_id NOT LIKE 'local:%'
 AND EXISTS(SELECT 1 FROM conversation_clear_state s WHERE s.conversation_id=NEW.conversation_id AND s.watermark>0
 AND (NEW.message_id GLOB '*[^0-9]*' OR substr(NEW.message_id,1,1) NOT BETWEEN '1' AND '9'
 OR length(NEW.message_id)>10 OR CAST(NEW.message_id AS INTEGER)>2147483647 OR CAST(NEW.message_id AS INTEGER)<=s.watermark))
BEGIN SELECT RAISE(ABORT,'Message precedes acknowledged history boundary'); END;
