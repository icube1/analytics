use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::auth::TenantScope;
use crate::db::{parse_optional_timestamp, parse_timestamp};
use crate::error::{ApiError, ApiResult};

#[derive(Clone, Debug)]
pub struct PortfolioDocumentHead {
    pub household_id: Uuid,
    pub portfolio_id: String,
    pub revision: i64,
    pub schema_version: i64,
    pub deleted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
pub struct PortfolioRevisionRecord {
    pub id: Uuid,
    pub household_id: Uuid,
    pub portfolio_id: String,
    pub revision: i64,
    pub payload_json: String,
    pub idempotency_key: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// A portfolio head together with the payload of its latest revision (if any).
#[derive(Clone, Debug)]
pub struct PortfolioDocumentRecord {
    pub head: PortfolioDocumentHead,
    pub payload: Option<serde_json::Value>,
}

#[derive(Clone)]
pub struct PortfolioRepository {
    pool: SqlitePool,
}

const HEAD_COLUMNS: &str =
    "household_id, portfolio_id, revision, schema_version, deleted_at, created_at, updated_at";

fn parse_head(
    household_id: String,
    portfolio_id: String,
    revision: i64,
    schema_version: i64,
    deleted_at: Option<String>,
    created_at: String,
    updated_at: String,
) -> ApiResult<PortfolioDocumentHead> {
    Ok(PortfolioDocumentHead {
        household_id: household_id.parse().map_err(|_| ApiError::Internal)?,
        portfolio_id,
        revision,
        schema_version,
        deleted_at: parse_optional_timestamp(deleted_at)?,
        created_at: parse_timestamp(&created_at)?,
        updated_at: parse_timestamp(&updated_at)?,
    })
}

impl PortfolioRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn ensure_document(
        &self,
        scope: TenantScope,
        portfolio_id: &str,
    ) -> ApiResult<PortfolioDocumentHead> {
        let household_id = scope.household_id();
        sqlx::query(
            "INSERT OR IGNORE INTO portfolio_documents (household_id, portfolio_id) VALUES (?1, ?2)",
        )
        .bind(household_id.to_string())
        .bind(portfolio_id)
        .execute(&self.pool)
        .await?;

        self.get_head(scope, portfolio_id).await
    }

    pub async fn get_head(
        &self,
        scope: TenantScope,
        portfolio_id: &str,
    ) -> ApiResult<PortfolioDocumentHead> {
        let row = sqlx::query_as::<_, (String, String, i64, i64, Option<String>, String, String)>(
            &format!(
                "SELECT {HEAD_COLUMNS} FROM portfolio_documents WHERE household_id = ?1 AND portfolio_id = ?2"
            ),
        )
        .bind(scope.household_id().to_string())
        .bind(portfolio_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ApiError::NotFound)?;

        parse_head(row.0, row.1, row.2, row.3, row.4, row.5, row.6)
    }

    /// All non-deleted portfolios for a household, newest head first, with the
    /// payload of each one's latest revision attached when present.
    pub async fn list_documents(
        &self,
        scope: TenantScope,
    ) -> ApiResult<Vec<PortfolioDocumentRecord>> {
        let rows = sqlx::query_as::<_, (String, String, i64, i64, Option<String>, String, String, Option<String>)>(
            "SELECT d.household_id, d.portfolio_id, d.revision, d.schema_version, d.deleted_at, d.created_at, d.updated_at, r.payload_json
             FROM portfolio_documents d
             LEFT JOIN portfolio_revisions r
               ON r.household_id = d.household_id
              AND r.portfolio_id = d.portfolio_id
              AND r.revision = d.revision
             WHERE d.household_id = ?1 AND d.deleted_at IS NULL
             ORDER BY d.portfolio_id",
        )
        .bind(scope.household_id().to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                let head = parse_head(row.0, row.1, row.2, row.3, row.4, row.5, row.6)?;
                let payload = row
                    .7
                    .map(|json| serde_json::from_str(&json))
                    .transpose()
                    .map_err(|_| ApiError::Internal)?;
                Ok(PortfolioDocumentRecord { head, payload })
            })
            .collect()
    }

    /// Number of non-deleted portfolios for a household.
    pub async fn count_active(&self, scope: TenantScope) -> ApiResult<i64> {
        let (count,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM portfolio_documents WHERE household_id = ?1 AND deleted_at IS NULL",
        )
        .bind(scope.household_id().to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(count)
    }

    /// Hard-delete a portfolio head. Revisions/history are intentionally kept.
    pub async fn delete_document(&self, scope: TenantScope, portfolio_id: &str) -> ApiResult<bool> {
        let result = sqlx::query(
            "DELETE FROM portfolio_documents WHERE household_id = ?1 AND portfolio_id = ?2",
        )
        .bind(scope.household_id().to_string())
        .bind(portfolio_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn get_latest_revision(
        &self,
        scope: TenantScope,
        portfolio_id: &str,
    ) -> ApiResult<Option<PortfolioRevisionRecord>> {
        let row = sqlx::query_as::<_, (String, String, String, i64, String, Option<String>, String)>(
            "SELECT id, household_id, portfolio_id, revision, payload_json, idempotency_key, created_at
             FROM portfolio_revisions
             WHERE household_id = ?1 AND portfolio_id = ?2
             ORDER BY revision DESC
             LIMIT 1",
        )
        .bind(scope.household_id().to_string())
        .bind(portfolio_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(|value| {
            Ok(PortfolioRevisionRecord {
                id: value.0.parse().map_err(|_| ApiError::Internal)?,
                household_id: value.1.parse().map_err(|_| ApiError::Internal)?,
                portfolio_id: value.2,
                revision: value.3,
                payload_json: value.4,
                idempotency_key: value.5,
                created_at: parse_timestamp(&value.6)?,
            })
        })
        .transpose()
    }

    pub async fn get_revision_by_idempotency(
        &self,
        scope: TenantScope,
        portfolio_id: &str,
        idempotency_key: &str,
    ) -> ApiResult<Option<PortfolioRevisionRecord>> {
        let row = sqlx::query_as::<_, (String, String, String, i64, String, Option<String>, String)>(
            "SELECT id, household_id, portfolio_id, revision, payload_json, idempotency_key, created_at
             FROM portfolio_revisions
             WHERE household_id = ?1 AND portfolio_id = ?2 AND idempotency_key = ?3",
        )
        .bind(scope.household_id().to_string())
        .bind(portfolio_id)
        .bind(idempotency_key)
        .fetch_optional(&self.pool)
        .await?;

        row.map(|value| {
            Ok(PortfolioRevisionRecord {
                id: value.0.parse().map_err(|_| ApiError::Internal)?,
                household_id: value.1.parse().map_err(|_| ApiError::Internal)?,
                portfolio_id: value.2,
                revision: value.3,
                payload_json: value.4,
                idempotency_key: value.5,
                created_at: parse_timestamp(&value.6)?,
            })
        })
        .transpose()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_revision(
        &self,
        scope: TenantScope,
        portfolio_id: &str,
        base_revision: i64,
        payload_json: &str,
        idempotency_key: Option<&str>,
    ) -> ApiResult<PortfolioRevisionRecord> {
        let household_id = scope.household_id();

        if let Some(key) = idempotency_key {
            if let Some(existing) = self
                .get_revision_by_idempotency(scope, portfolio_id, key)
                .await?
            {
                return Ok(existing);
            }
        }

        let mut tx = self.pool.begin().await?;

        let head_row = sqlx::query_as::<_, (String, String, i64, i64, Option<String>, String, String)>(
            &format!(
                "SELECT {HEAD_COLUMNS} FROM portfolio_documents WHERE household_id = ?1 AND portfolio_id = ?2"
            ),
        )
        .bind(household_id.to_string())
        .bind(portfolio_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;

        if head_row.2 != base_revision {
            return Err(ApiError::RevisionConflict {
                expected: base_revision,
                actual: head_row.2,
            });
        }

        let next_revision = head_row.2 + 1;
        let revision_id = Uuid::new_v4();

        sqlx::query(
            "UPDATE portfolio_documents
             SET revision = ?3, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE household_id = ?1 AND portfolio_id = ?2",
        )
        .bind(household_id.to_string())
        .bind(portfolio_id)
        .bind(next_revision)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO portfolio_revisions
             (id, household_id, portfolio_id, revision, payload_json, idempotency_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(revision_id.to_string())
        .bind(household_id.to_string())
        .bind(portfolio_id)
        .bind(next_revision)
        .bind(payload_json)
        .bind(idempotency_key)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(PortfolioRevisionRecord {
            id: revision_id,
            household_id,
            portfolio_id: portfolio_id.to_owned(),
            revision: next_revision,
            payload_json: payload_json.to_owned(),
            idempotency_key: idempotency_key.map(str::to_owned),
            created_at: Utc::now(),
        })
    }
}
