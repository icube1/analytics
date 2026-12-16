use crate::auth::Authenticated;
use crate::error::{ApiError, ApiResult};
use crate::merge::{
    build_summary_document, combine_broker_reports, merge_portfolio_document,
    sanitize_portfolio_id, DEFAULT_PORTFOLIO_ID,
};
use crate::models::portfolio::{
    AccountDeleteResponse, CreatePortfolioRequest, PortfolioListResponse, PortfolioSummary,
    PortfolioSummaryResponse, PortfolioSyncRequest, PortfolioSyncResponse,
    PORTFOLIO_SCHEMA_VERSION,
};
use crate::repositories::{IdempotencyRepository, PortfolioDocumentRecord, PortfolioRepository};
use crate::state::AppState;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/portfolio",
            get(get_portfolio)
                .put(put_portfolio)
                .delete(delete_portfolio),
        )
        .route(
            "/portfolio/list",
            get(list_portfolios).post(create_portfolio),
        )
        .route("/portfolio/summary", get(get_summary))
        .route("/portfolio/account", delete(delete_account))
}

#[derive(Deserialize)]
struct PortfolioQuery {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    portfolio: Option<String>,
}

fn portfolio_id_from(query: &PortfolioQuery) -> String {
    let raw = query
        .id
        .clone()
        .or_else(|| query.portfolio.clone())
        .unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        DEFAULT_PORTFOLIO_ID.to_owned()
    } else {
        sanitize_portfolio_id(trimmed)
    }
}

fn endpoint_for(portfolio_id: &str) -> String {
    format!("PUT /api/v1/portfolio?id={portfolio_id}")
}

fn summary_from_record(record: &PortfolioDocumentRecord) -> PortfolioSummary {
    let payload = record.payload.as_ref();
    let accounts = payload
        .and_then(|doc| doc.get("brokerAccounts"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    PortfolioSummary {
        id: record.head.portfolio_id.clone(),
        group_id: payload
            .and_then(|doc| doc.get("groupId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        title: payload
            .and_then(|doc| doc.get("title"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        updated_at: record.head.updated_at.to_rfc3339(),
        accounts,
    }
}

async fn get_portfolio(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    Query(query): Query<PortfolioQuery>,
) -> ApiResult<Json<PortfolioSyncResponse>> {
    let scope = auth.scope();
    let portfolio_id = portfolio_id_from(&query);
    let p = PortfolioRepository::new(state.pool().clone());

    let head = match p.get_head(scope, &portfolio_id).await {
        Ok(head) => head,
        Err(ApiError::NotFound) if portfolio_id == DEFAULT_PORTFOLIO_ID => {
            p.ensure_document(scope, &portfolio_id).await?
        }
        Err(error) => return Err(error),
    };

    let latest = p.get_latest_revision(scope, &portfolio_id).await?;
    let document = latest
        .as_ref()
        .and_then(|r| serde_json::from_str(&r.payload_json).ok())
        .unwrap_or_else(|| json!({}));

    Ok(Json(PortfolioSyncResponse {
        schema_version: PORTFOLIO_SCHEMA_VERSION,
        revision: head.revision,
        household_id: auth.context.household_id.to_string(),
        document,
        updated_at: head.updated_at.to_rfc3339(),
    }))
}

async fn put_portfolio(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    headers: HeaderMap,
    Query(query): Query<PortfolioQuery>,
    Json(body): Json<PortfolioSyncRequest>,
) -> ApiResult<(StatusCode, Json<PortfolioSyncResponse>)> {
    let scope = auth.scope();
    let portfolio_id = portfolio_id_from(&query);
    body.validate()
        .map_err(|message| ApiError::BadRequest { message })?;

    let endpoint = endpoint_for(&portfolio_id);
    let key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .or(body.idempotency_key.clone());

    if let Some(k) = key.as_deref() {
        let cache = IdempotencyRepository::new(state.pool().clone());
        if let Some(c) = cache.get(scope, &endpoint, k).await? {
            let response: PortfolioSyncResponse =
                serde_json::from_str(&c.response_json).map_err(|_| ApiError::Internal)?;
            return Ok((
                StatusCode::from_u16(c.status_code as u16).unwrap_or(StatusCode::OK),
                Json(response),
            ));
        }
    }

    let p = PortfolioRepository::new(state.pool().clone());
    p.ensure_document(scope, &portfolio_id).await?;

    let current = p
        .get_latest_revision(scope, &portfolio_id)
        .await?
        .and_then(|record| serde_json::from_str::<Value>(&record.payload_json).ok());

    let mut merged = merge_portfolio_document(current.as_ref(), &body.document);
    // The id is always taken from the query: the body cannot rewrite another portfolio.
    if let Some(obj) = merged.as_object_mut() {
        obj.insert("id".to_owned(), Value::String(portfolio_id.clone()));
    }

    let payload = serde_json::to_string(&merged).map_err(|_| ApiError::Internal)?;
    let rev = p
        .upsert_revision(
            scope,
            &portfolio_id,
            body.base_revision,
            &payload,
            key.as_deref(),
        )
        .await?;
    let head = p.get_head(scope, &portfolio_id).await?;

    let response = PortfolioSyncResponse {
        schema_version: PORTFOLIO_SCHEMA_VERSION,
        revision: rev.revision,
        household_id: auth.context.household_id.to_string(),
        document: merged,
        updated_at: head.updated_at.to_rfc3339(),
    };

    if let Some(k) = key.as_deref() {
        let cache = IdempotencyRepository::new(state.pool().clone());
        let json = serde_json::to_string(&response).map_err(|_| ApiError::Internal)?;
        cache
            .store(
                scope,
                &endpoint,
                k,
                i64::from(StatusCode::OK.as_u16()),
                &json,
                state.config().idempotency_ttl,
            )
            .await?;
    }

    Ok((StatusCode::OK, Json(response)))
}

async fn delete_portfolio(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    Query(query): Query<PortfolioQuery>,
) -> ApiResult<Json<Value>> {
    let scope = auth.scope();
    let portfolio_id = portfolio_id_from(&query);

    if portfolio_id == DEFAULT_PORTFOLIO_ID {
        return Err(ApiError::BadRequest {
            message: "cannot delete the default portfolio".to_owned(),
        });
    }

    let p = PortfolioRepository::new(state.pool().clone());
    // 404 when the portfolio does not exist.
    p.get_head(scope, &portfolio_id).await?;

    let count = p.count_active(scope).await?;
    if count <= 1 {
        return Err(ApiError::BadRequest {
            message: "cannot delete the last portfolio".to_owned(),
        });
    }

    p.delete_document(scope, &portfolio_id).await?;

    Ok(Json(
        json!({ "ok": true, "id": portfolio_id, "deleted": true }),
    ))
}

async fn list_portfolios(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
) -> ApiResult<Json<PortfolioListResponse>> {
    let scope = auth.scope();
    let p = PortfolioRepository::new(state.pool().clone());
    let docs = p.list_documents(scope).await?;
    let portfolios = docs.iter().map(summary_from_record).collect();
    Ok(Json(PortfolioListResponse { portfolios }))
}

fn generate_portfolio_id() -> String {
    format!("portfolio-{}", uuid::Uuid::new_v4().simple())
}

async fn create_portfolio(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    Json(body): Json<CreatePortfolioRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let scope = auth.scope();
    let p = PortfolioRepository::new(state.pool().clone());

    let portfolio_id = match body.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => sanitize_portfolio_id(raw),
        None => generate_portfolio_id(),
    };

    if p.get_head(scope, &portfolio_id).await.is_ok() {
        return Err(ApiError::Conflict {
            message: format!("portfolio already exists: {portfolio_id}"),
        });
    }

    let now = chrono::Utc::now().to_rfc3339();
    let mut document = json!({
        "id": portfolio_id,
        "version": 1,
        "updatedAt": now,
        "brokerReport": null,
        "brokerAccounts": [],
        "brokerSnapshots": [],
        "debtBalanceHistory": [],
        "forecastPlans": [],
        "customAssets": { "items": [], "otherDebts": [] },
    });
    if let Some(title) = body
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        document["title"] = Value::String(title.to_owned());
    }
    if let Some(group_id) = body.group_id.as_deref() {
        document["groupId"] = Value::String(group_id.to_owned());
    }

    let payload = serde_json::to_string(&document).map_err(|_| ApiError::Internal)?;
    p.ensure_document(scope, &portfolio_id).await?;
    p.upsert_revision(scope, &portfolio_id, 0, &payload, None)
        .await?;

    Ok((StatusCode::CREATED, Json(document)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SummaryQuery {
    #[serde(default)]
    group_id: Option<String>,
}

async fn get_summary(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    Query(query): Query<SummaryQuery>,
) -> ApiResult<Json<PortfolioSummaryResponse>> {
    let scope = auth.scope();
    let p = PortfolioRepository::new(state.pool().clone());
    let docs = p.list_documents(scope).await?;

    let portfolios: Vec<PortfolioSummary> = docs.iter().map(summary_from_record).collect();

    let filtered: Vec<Value> = docs
        .iter()
        .filter_map(|record| record.payload.clone())
        .filter(|doc| match query.group_id.as_deref() {
            Some(group_id) => doc.get("groupId").and_then(Value::as_str) == Some(group_id),
            None => true,
        })
        .collect();

    let summary = build_summary_document(&filtered, query.group_id.as_deref());

    Ok(Json(PortfolioSummaryResponse {
        portfolios,
        summary,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountQuery {
    #[serde(default)]
    portfolio: Option<String>,
    #[serde(default)]
    account: Option<String>,
}

async fn delete_account(
    State(state): State<AppState>,
    Extension(auth): Extension<Authenticated>,
    Query(query): Query<AccountQuery>,
) -> ApiResult<Json<AccountDeleteResponse>> {
    let scope = auth.scope();
    let portfolio_id = sanitize_portfolio_id(
        query
            .portfolio
            .as_deref()
            .unwrap_or(DEFAULT_PORTFOLIO_ID)
            .trim(),
    );
    let account_key = query.account.as_deref().unwrap_or("").trim().to_lowercase();
    if account_key.is_empty() {
        return Err(ApiError::BadRequest {
            message: "account is required".to_owned(),
        });
    }

    let p = PortfolioRepository::new(state.pool().clone());
    let head = p.get_head(scope, &portfolio_id).await?;
    let current = p
        .get_latest_revision(scope, &portfolio_id)
        .await?
        .and_then(|record| serde_json::from_str::<Value>(&record.payload_json).ok())
        .unwrap_or_else(|| json!({}));

    let accounts: Vec<Value> = current
        .get("brokerAccounts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .to_vec();

    let remaining: Vec<Value> = accounts
        .iter()
        .filter(|account| {
            let by_id = account
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let by_contract = account
                .get("contract")
                .and_then(Value::as_str)
                .or_else(|| {
                    account
                        .get("report")
                        .and_then(|r| r.get("contract"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("")
                .to_lowercase();
            by_id != account_key && by_contract != account_key
        })
        .cloned()
        .collect();

    if remaining.len() == accounts.len() {
        return Err(ApiError::NotFound);
    }

    let report_inputs: Vec<Value> = remaining
        .iter()
        .filter_map(|account| account.get("report").cloned())
        .collect();
    let broker_report = combine_broker_reports(&report_inputs);

    let mut next = current;
    next["id"] = Value::String(portfolio_id.clone());
    next["brokerAccounts"] = Value::Array(remaining.clone());
    next["brokerReport"] = broker_report;
    next["version"] = Value::from(1);
    next["updatedAt"] = Value::String(chrono::Utc::now().to_rfc3339());

    let payload = serde_json::to_string(&next).map_err(|_| ApiError::Internal)?;
    p.upsert_revision(scope, &portfolio_id, head.revision, &payload, None)
        .await?;

    Ok(Json(AccountDeleteResponse {
        ok: true,
        portfolio_id,
        removed: accounts.len() - remaining.len(),
        accounts: remaining.len(),
    }))
}
