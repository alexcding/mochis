CREATE TABLE IF NOT EXISTS bots (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    effort TEXT NOT NULL DEFAULT '',
    avatar TEXT NOT NULL DEFAULT '',
    access TEXT NOT NULL DEFAULT 'workspace',
    auto_approve INTEGER NOT NULL DEFAULT 0,
    preview TEXT NOT NULL DEFAULT '',
    read_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;

-- A bot's chat is one or more threads. Clearing what it has in mind starts another, and the page shows them all.
CREATE TABLE IF NOT EXISTS threads (
    id TEXT PRIMARY KEY,
    bot TEXT NOT NULL REFERENCES bots (id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    UNIQUE (bot, place)
) STRICT;

CREATE TABLE IF NOT EXISTS memories (
    id TEXT PRIMARY KEY,
    bot TEXT NOT NULL REFERENCES bots (id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('user', 'bot')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS memories_of ON memories (bot, updated_at);

CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;

-- What runs by itself, and when it runs next.
CREATE TABLE IF NOT EXISTS routines (
    id TEXT PRIMARY KEY,
    -- Whose it is: a bot's, or a group's.
    bot TEXT REFERENCES bots (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    instruction TEXT NOT NULL,
    active INTEGER NOT NULL,
    timezone TEXT NOT NULL,
    schedule TEXT NOT NULL,
    next_run_at TEXT,
    counts_from TEXT NOT NULL,
    created_at TEXT NOT NULL,
    grp TEXT REFERENCES groups (id) ON DELETE CASCADE,
    CHECK ((bot IS NULL) <> (grp IS NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS routines_due ON routines (next_run_at) WHERE active = 1;

-- The messages a routine sent, so the chat shows them as its runs.
CREATE TABLE IF NOT EXISTS runs (
    message TEXT PRIMARY KEY,
    routine TEXT NOT NULL,
    bot TEXT NOT NULL REFERENCES bots (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    at TEXT NOT NULL
) STRICT;

-- Groups: several bots and the user in one chat. One bot leads it, and gets what names nobody.
CREATE TABLE IF NOT EXISTS groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    instructions TEXT NOT NULL DEFAULT '',
    lead TEXT NOT NULL,
    read_through INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS members (
    grp TEXT NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    bot TEXT NOT NULL REFERENCES bots (id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    -- The thread the bot talks in for this group, and how much of the group it has been told.
    thread TEXT,
    seen INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (grp, bot)
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS members_thread ON members (thread);

CREATE TABLE IF NOT EXISTS said (
    grp TEXT NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    sequence INTEGER NOT NULL,
    id TEXT NOT NULL UNIQUE,
    -- Empty for the user.
    bot TEXT NOT NULL,
    text TEXT NOT NULL,
    task TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    PRIMARY KEY (grp, sequence)
) STRICT;

-- One bot's part: what it was asked, until it has answered.
CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    grp TEXT NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    bot TEXT NOT NULL,
    instruction TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('running', 'completed', 'stopped', 'failed')),
    error TEXT NOT NULL DEFAULT '',
    -- How many bots handed it on before this one, so that they can't do so forever.
    hops INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    -- Whether its bot was given it. A bot has one at a time in a group, and the others wait their turn here.
    started INTEGER NOT NULL DEFAULT 0
) STRICT;

-- Side threads: a talk that starts from one of a bot's messages, knows the chat up to there, and leaves it alone.
CREATE TABLE IF NOT EXISTS sides (
    id TEXT PRIMARY KEY,
    bot TEXT NOT NULL REFERENCES bots (id) ON DELETE CASCADE,
    source_message TEXT NOT NULL,
    title TEXT NOT NULL,
    outcome TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
) STRICT;

-- The user's reaction to a message of a bot's chat: one emoji, or none.
CREATE TABLE IF NOT EXISTS reactions (
    message TEXT PRIMARY KEY,
    bot TEXT NOT NULL REFERENCES bots (id) ON DELETE CASCADE,
    emoji TEXT NOT NULL
) STRICT;
