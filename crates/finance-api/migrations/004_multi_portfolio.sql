-- 004_multi_portfolio.sql
--
-- Multi-portfolio support: portfolio documents are keyed by
-- (household_id, portfolio_id) instead of household_id alone. The default
-- portfolio id is 'default'; every existing row is seeded as 'default' so
-- single-document households keep working unchanged. Revisions/history are
-- preserved: portfolio_revisions gains the same portfolio_id column.

-- portfolio_documents: rebuild with a composite primary key.
CREATE TABLE portfolio_documents_new (
    household_id TEXT NOT NULL REFERENCES households(id) ON DELETE CASCADE,
    portfolio_id TEXT NOT NULL DEFAULT 'default',
    revision INTEGER NOT NULL DEFAULT 0,
    schema_version INTEGER NOT NULL DEFAULT 1,
    deleted_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (household_id, portfolio_id)
);

INSERT INTO portfolio_documents_new
    (household_id, portfolio_id, revision, schema_version, deleted_at, created_at, updated_at)
SELECT household_id, 'default', revision, schema_version, deleted_at, created_at, updated_at
FROM portfolio_documents;

DROP TABLE portfolio_documents;
ALTER TABLE portfolio_documents_new RENAME TO portfolio_documents;

-- portfolio_revisions: rebuild with portfolio_id and (household_id, portfolio_id, revision)
-- uniqueness, then recreate the idempotency lookup index.
CREATE TABLE portfolio_revisions_new (
    id TEXT PRIMARY KEY NOT NULL,
    household_id TEXT NOT NULL REFERENCES households(id) ON DELETE CASCADE,
    portfolio_id TEXT NOT NULL DEFAULT 'default',
    revision INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    idempotency_key TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (household_id, portfolio_id, revision)
);

INSERT INTO portfolio_revisions_new
    (id, household_id, portfolio_id, revision, payload_json, idempotency_key, created_at)
SELECT id, household_id, 'default', revision, payload_json, idempotency_key, created_at
FROM portfolio_revisions;

DROP TABLE portfolio_revisions;
ALTER TABLE portfolio_revisions_new RENAME TO portfolio_revisions;

CREATE UNIQUE INDEX idx_portfolio_revisions_idempotency
    ON portfolio_revisions (household_id, portfolio_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

CREATE INDEX idx_portfolio_revisions_household
    ON portfolio_revisions (household_id, portfolio_id, revision);
