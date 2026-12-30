CREATE TABLE knowledge_generation (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    project_id BLOB NOT NULL,
    document_sha256 TEXT,
    prefix_sha256 TEXT NOT NULL,
    property_count INTEGER NOT NULL,
    revision_count INTEGER NOT NULL,
    usage_count INTEGER NOT NULL
) STRICT;

CREATE TABLE knowledge_properties (
    id BLOB PRIMARY KEY NOT NULL
) STRICT;

CREATE TABLE knowledge_revisions (
    id BLOB PRIMARY KEY NOT NULL,
    property_id BLOB NOT NULL REFERENCES knowledge_properties(id) ON DELETE CASCADE,
    assertion_id BLOB NOT NULL,
    revision_number INTEGER NOT NULL,
    UNIQUE (assertion_id, revision_number)
) STRICT;

CREATE TABLE knowledge_links (
    kind INTEGER NOT NULL CHECK (kind IN (0, 1)),
    ordinal INTEGER NOT NULL,
    support_ordinal INTEGER NOT NULL,
    property_id BLOB NOT NULL REFERENCES knowledge_properties(id) ON DELETE CASCADE,
    revision_id BLOB REFERENCES knowledge_revisions(id) ON DELETE CASCADE,
    branch_id BLOB,
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    document_id BLOB,
    source_revision BLOB,
    block_id BLOB,
    byte_start INTEGER,
    byte_end INTEGER,
    PRIMARY KEY (kind, ordinal, support_ordinal)
) STRICT;

CREATE INDEX knowledge_links_by_property
    ON knowledge_links(property_id, kind, ordinal, support_ordinal);
CREATE INDEX knowledge_links_by_assertion ON knowledge_links(revision_id);
CREATE INDEX knowledge_links_by_source
    ON knowledge_links(document_id, source_revision, block_id, byte_start, byte_end);
