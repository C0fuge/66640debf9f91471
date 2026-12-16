-- Ordinary receipt metadata scoped to the current DM's peer.
-- Clear removes sightings while retaining the read frontier.
CREATE TABLE local_activity_read_frontier (
    conversation_id INTEGER PRIMARY KEY REFERENCES conversation(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL,
    max_message_id INTEGER NOT NULL CHECK(max_message_id BETWEEN 1 AND 2147483647)
) STRICT;
