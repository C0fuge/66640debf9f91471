-- New local choices contain no filesystem references. The legacy wallpaper
-- column still holds imported choices until the user replaces them.
CREATE TABLE IF NOT EXISTS conversation_wallpaper (
    conversation_id INTEGER PRIMARY KEY REFERENCES conversation(id) ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK(version > 0),
    preset TEXT CHECK(preset IN ('dune','lagoon','orchard','dusk','ember','slate','honey','tide','thicket','paper')),
    image BLOB CHECK(length(image) BETWEEN 1 AND 2097152),
    CHECK(preset IS NULL OR image IS NULL)
) STRICT;
