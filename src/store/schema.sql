-- The tables of the store. A change here needs a new step in moves.rs, which brings a store in use to it.
--
-- A memory is never deleted, so its number and its ids are never used again. All times are texts in UTC, so that they sort.
--
-- Every index is there for the questions named beside it; the test in tests.rs fails when a question reads a whole table,
-- and when an index is used by none. No statistics are kept: a question is answered the same way in a store of any size.

CREATE TABLE projects (
    n INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE CHECK (name <> '')
) STRICT;

CREATE TABLE memories (
    n INTEGER PRIMARY KEY,
    -- Both are drawn at random by src/ids.rs, behind the letter of this program. The short one is what everybody sees and gives; the long one stands beside it.
    id TEXT NOT NULL UNIQUE CHECK (id GLOB 't-?????' AND substr(id, 3) NOT GLOB '*[^2-9b-df-hjkmnp-tv-z]*'),
    long_id TEXT NOT NULL UNIQUE CHECK (length(long_id) = 32 AND long_id GLOB '74*' AND long_id NOT GLOB '*[^0-9a-f]*'),
    project INTEGER REFERENCES projects(n), -- without one it is global
    text TEXT NOT NULL CHECK (text <> ''),
    pinned INTEGER NOT NULL CHECK (pinned IN (0, 1)),
    source TEXT CHECK (source <> ''),
    created_at TEXT NOT NULL CHECK (created_at GLOB '????-??-??T*+00:00'),
    gone_at TEXT CHECK (gone_at GLOB '????-??-??T*+00:00'),
    way INTEGER NOT NULL, -- in which the vector was made; 0 when it is still to be made
    embedding BLOB NOT NULL, -- the last, because what stands behind it is reached only through it
    CHECK (way = 0 OR length(embedding) = 3072)
) STRICT;
-- All that can be found, the newest first, and how many there are.
CREATE INDEX memories_living ON memories(gone_at, created_at, n, project, pinned);
-- Whether a memory is in a project.
CREATE INDEX memories_project ON memories(project);

-- A memory as everything that reads one takes it.
CREATE VIEW memories_shown AS
    SELECT m.n, m.id, p.name AS project, m.text, m.pinned, m.source, m.created_at, m.gone_at
    FROM memories m LEFT JOIN projects p ON p.n = m.project;

-- Two memories that belong together, each pair once.
CREATE TABLE links (
    a INTEGER NOT NULL REFERENCES memories(n),
    b INTEGER NOT NULL REFERENCES memories(n),
    created_at TEXT NOT NULL CHECK (created_at GLOB '????-??-??T*+00:00'),
    PRIMARY KEY (a, b),
    CHECK (a < b)
) STRICT, WITHOUT ROWID;
-- The links of a memory that is the second of its pair.
CREATE INDEX links_back ON links(b);

-- The links seen from either end.
CREATE VIEW linked AS
    SELECT a AS memory, b AS other, created_at FROM links
    UNION ALL SELECT b, a, created_at FROM links;

CREATE TABLE history (
    n INTEGER PRIMARY KEY,
    memory INTEGER NOT NULL REFERENCES memories(n),
    at TEXT NOT NULL CHECK (at GLOB '????-??-??T*+00:00'),
    event TEXT NOT NULL CHECK (event IN ('imported', 'changed', 'replaced', 'restored; it had been replaced', 'forgotten')),
    other INTEGER REFERENCES memories(n), -- the one that took its place
    reason TEXT CHECK (reason <> ''),
    old_text TEXT CHECK (old_text <> ''),
    CHECK (other <> memory),
    CHECK ((other IS NOT NULL) = (event IN ('replaced', 'restored; it had been replaced'))),
    CHECK (old_text IS NULL OR event = 'changed'),
    CHECK (reason IS NOT NULL OR event <> 'forgotten')
) STRICT;
-- What happened to a memory, and by which it was replaced.
CREATE INDEX history_memory ON history(memory);
-- What a memory took the place of.
CREATE INDEX history_other ON history(other) WHERE other IS NOT NULL;

-- The words of all memories; the texts themselves stand only in their table.
CREATE VIRTUAL TABLE memories_fts USING fts5(text, content='memories', content_rowid='n');
CREATE TRIGGER memories_fts_insert AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts(rowid, text) VALUES (new.n, new.text);
END;
CREATE TRIGGER memories_fts_update AFTER UPDATE OF text ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.n, old.text);
    INSERT INTO memories_fts(rowid, text) VALUES (new.n, new.text);
END;
