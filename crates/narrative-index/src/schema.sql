CREATE TABLE indexed_documents (
    document_id BLOB PRIMARY KEY NOT NULL,
    revision_id BLOB NOT NULL,
    revision_sha256 TEXT NOT NULL,
    chapter_index INTEGER NOT NULL
) STRICT;

CREATE TABLE indexed_blocks (
    id INTEGER PRIMARY KEY,
    document_id BLOB NOT NULL REFERENCES indexed_documents(document_id) ON DELETE CASCADE,
    scene_index INTEGER NOT NULL,
    block_index INTEGER NOT NULL
) STRICT;

CREATE INDEX indexed_blocks_by_document ON indexed_blocks(document_id);

CREATE VIRTUAL TABLE manuscript_fts USING fts5(
    search_text,
    content = '',
    contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);
