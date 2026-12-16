use axum::extract::State;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::Utc;
use serde_json::{json, Value};

use crate::auth::Authenticated;
use crate::error::{ApiError, ApiResult};
use crate::import::{
    merge_pushed_document, restore_portfolio_document, validate_backup, FULL_BACKUP_FORMAT_VERSION,
};
use crate::merge::{sanitize_portfolio_id, DEFAULT_PORTFOLIO_ID};
use crate::models::import::{BackupApplyResponse, BackupFullExportResponse, BackupStatementExport};
use crate::repositories::{PortfolioRepository, StatementRepository};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/backup/full", get(full_backup))
        .route("/backup/import", post(import_backup))
        .route("/backup", post(push_backup))
}

/// The portfolio id a backup document belongs to. Missing/empty → "default".
fn portfolio_id_of(document: &Value) -> String {
    sanitize_portfolio_id(
        document
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_PORTFOLIO_ID),
    )
}

/// Force the document's `id` to the target portfolio id so a tampered backup
/// cannot write into another portfolio.
fn with_forced_id(mut document: Value, portfolio_id: &str) -> Value {
    if let Some(obj) = document.as_object_mut() {
        obj.insert("id".to_owned(), Value::String(portfolio_id.to_owned()));
    }
    document
}

async fn full_backup(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
) -> ApiResult<Json<BackupFullExportResponse>> {
    let scope = auth.scope();
    let portfolio_repo = PortfolioRepository::new(state.pool().clone());
    // Empty households still export at least the default portfolio.
    portfolio_repo
        .ensure_document(scope, DEFAULT_PORTFOLIO_ID)
        .await?;
    let docs = portfolio_repo.list_documents(scope).await?;

    let portfolios: Vec<Value> = docs
        .iter()
        .map(|record| match &record.payload {
            Some(payload) => with_forced_id(payload.clone(), &record.head.portfolio_id),
            None => json!({ "id": record.head.portfolio_id, "version": 1 }),
        })
        .collect();

    let statement_repo = StatementRepository::new(state.pool().clone());
    let records = statement_repo.list_for_household(scope).await?;
    let mut statements = Vec::with_capacity(records.len());
    for record in records {
        let bytes = statement_repo.read_content(scope, record.id).await?;
        let content = String::from_utf8(bytes).map_err(|_| ApiError::Internal)?;
        statements.push(BackupStatementExport {
            file_name: record.file_name,
            content,
        });
    }

    Ok(Json(BackupFullExportResponse {
        format_version: FULL_BACKUP_FORMAT_VERSION,
        exported_at: Utc::now().to_rfc3339(),
        active_portfolio_id: Some(DEFAULT_PORTFOLIO_ID.to_owned()),
        portfolios,
        statements,
    }))
}

/// POST /backup/import — восстановление полного снимка: каждый портфель из
/// бекапа перезаписывается (непустой taxProfile сохраняется, если входящий
/// пустой), отсутствующие на сервере портфели не удаляются, выписки заменяются.
async fn import_backup(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<BackupApplyResponse>> {
    let scope = auth.scope();
    let backup = validate_backup(&body).map_err(|message| ApiError::BadRequest { message })?;
    let exported_at = backup.exported_at().to_owned();
    let format_version = backup.format_version();

    let portfolio_repo = PortfolioRepository::new(state.pool().clone());
    for document in backup.portfolios() {
        let portfolio_id = portfolio_id_of(document);
        let head = portfolio_repo.ensure_document(scope, &portfolio_id).await?;
        let existing = portfolio_repo
            .get_latest_revision(scope, &portfolio_id)
            .await?
            .and_then(|record| serde_json::from_str::<Value>(&record.payload_json).ok());
        let restored = restore_portfolio_document(existing.as_ref(), document);
        let restored = with_forced_id(restored, &portfolio_id);
        let payload = serde_json::to_string(&restored).map_err(|_| ApiError::Internal)?;
        portfolio_repo
            .upsert_revision(scope, &portfolio_id, head.revision, &payload, None)
            .await?;
    }

    let statement_repo = StatementRepository::new(state.pool().clone());
    statement_repo.delete_all_for_household(scope).await?;
    for entry in backup.statements() {
        statement_repo
            .create_with_content(
                scope,
                "csv",
                &entry.file_name,
                None,
                entry.content.as_bytes(),
                "backup",
                Some(auth.context.user_id),
                "{}",
            )
            .await?;
    }

    Ok(Json(BackupApplyResponse {
        ok: true,
        format_version,
        exported_at,
        portfolios: backup.portfolios().len(),
        statements: backup.statements().len(),
    }))
}

/// POST /backup — пуш из браузера (merge): непустые поля клиента побеждают,
/// пустые массивы/отсутствующий taxProfile не затирают серверные данные,
/// выписки только upsert (без удаления отсутствующих). Для v1 работает как
/// раньше (один портфель), для v2 — по каждому портфелю из массива.
async fn push_backup(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<BackupApplyResponse>> {
    let scope = auth.scope();
    let backup = validate_backup(&body).map_err(|message| ApiError::BadRequest { message })?;
    let exported_at = backup.exported_at().to_owned();
    let format_version = backup.format_version();

    let portfolio_repo = PortfolioRepository::new(state.pool().clone());
    for document in backup.portfolios() {
        let portfolio_id = portfolio_id_of(document);
        let head = portfolio_repo.ensure_document(scope, &portfolio_id).await?;
        let existing = portfolio_repo
            .get_latest_revision(scope, &portfolio_id)
            .await?
            .and_then(|record| serde_json::from_str::<Value>(&record.payload_json).ok());
        let merged = merge_pushed_document(existing.as_ref(), document);
        let merged = with_forced_id(merged, &portfolio_id);
        let payload = serde_json::to_string(&merged).map_err(|_| ApiError::Internal)?;
        portfolio_repo
            .upsert_revision(scope, &portfolio_id, head.revision, &payload, None)
            .await?;
    }

    let statement_repo = StatementRepository::new(state.pool().clone());
    for entry in backup.statements() {
        statement_repo
            .upsert_by_file_name(
                scope,
                "csv",
                &entry.file_name,
                None,
                entry.content.as_bytes(),
                "backup",
                Some(auth.context.user_id),
                "{}",
            )
            .await?;
    }

    Ok(Json(BackupApplyResponse {
        ok: true,
        format_version,
        exported_at,
        portfolios: backup.portfolios().len(),
        statements: backup.statements().len(),
    }))
}
