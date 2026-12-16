use axum::extract::State;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::Utc;

use crate::auth::Authenticated;
use crate::error::{ApiError, ApiResult};
use crate::import::{
    merge_pushed_document, restore_portfolio_document, validate_backup,
    FULL_BACKUP_FORMAT_VERSION,
};
use crate::models::import::{BackupApplyResponse, BackupFullExportResponse, BackupStatementExport};
use crate::repositories::{PortfolioRepository, StatementRepository};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/backup/full", get(full_backup))
        .route("/backup/import", post(import_backup))
        .route("/backup", post(push_backup))
}

async fn full_backup(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
) -> ApiResult<Json<BackupFullExportResponse>> {
    let scope = auth.scope();
    let portfolio_repo = PortfolioRepository::new(state.pool().clone());
    portfolio_repo.ensure_document(scope).await?;
    let latest = portfolio_repo
        .get_latest_revision(scope)
        .await?
        .ok_or(ApiError::NotFound)?;
    let mut document: serde_json::Value =
        serde_json::from_str(&latest.payload_json).map_err(|_| ApiError::Internal)?;

    let id = document
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| "default".to_owned());
    if document.get("id").is_none() {
        if let Some(obj) = document.as_object_mut() {
            obj.insert("id".to_owned(), serde_json::Value::String(id.clone()));
        }
    }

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
        active_portfolio_id: Some(id),
        portfolios: vec![document],
        statements,
    }))
}

/// POST /backup/import — восстановление полного снимка: документ перезаписывается,
/// выписки заменяются (непустой taxProfile сохраняется, если входящий пустой).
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
    let head = portfolio_repo.ensure_document(scope).await?;
    let existing = portfolio_repo
        .get_latest_revision(scope)
        .await?
        .and_then(|record| serde_json::from_str::<serde_json::Value>(&record.payload_json).ok());

    let restored = restore_portfolio_document(existing.as_ref(), backup.primary_portfolio());
    let payload = serde_json::to_string(&restored).map_err(|_| ApiError::Internal)?;
    portfolio_repo
        .upsert_revision(scope, head.revision, &payload, None)
        .await?;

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
        portfolios: 1,
        statements: backup.statements().len(),
    }))
}

/// POST /backup — пуш из браузера (merge): непустые поля клиента побеждают,
/// пустые массивы/отсутствующий taxProfile не затирают серверные данные,
/// выписки только upsert (без удаления отсутствующих).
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
    let head = portfolio_repo.ensure_document(scope).await?;
    let existing = portfolio_repo
        .get_latest_revision(scope)
        .await?
        .and_then(|record| serde_json::from_str::<serde_json::Value>(&record.payload_json).ok());

    let merged = merge_pushed_document(existing.as_ref(), backup.primary_portfolio());
    let payload = serde_json::to_string(&merged).map_err(|_| ApiError::Internal)?;
    portfolio_repo
        .upsert_revision(scope, head.revision, &payload, None)
        .await?;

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
        portfolios: 1,
        statements: backup.statements().len(),
    }))
}
