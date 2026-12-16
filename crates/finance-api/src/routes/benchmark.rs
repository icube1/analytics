//! `GET /api/v1/market-benchmark` — port of Next's `app/api/market-benchmark/route.ts`.
//!
//! Returns MOEX index + CBR FX benchmark returns for a `[from, to]` period,
//! backed by a daily disk cache. Errors mirror the Next contract: a plain
//! `{ "error": "..." }` body with the same statuses and messages.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::NaiveDate;
use serde::Deserialize;

use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/market-benchmark", get(get_market_benchmark))
}

#[derive(Debug, Deserialize)]
struct BenchmarkQuery {
    from: Option<String>,
    to: Option<String>,
}

async fn get_market_benchmark(
    State(state): State<AppState>,
    Query(query): Query<BenchmarkQuery>,
) -> Response {
    let from = match query.from.as_deref().filter(|s| !s.is_empty()) {
        Some(value) => value,
        None => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "Укажите параметры from и to (YYYY-MM-DD)",
            );
        }
    };
    let to = match query.to.as_deref().filter(|s| !s.is_empty()) {
        Some(value) => value,
        None => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "Укажите параметры from и to (YYYY-MM-DD)",
            );
        }
    };

    if !is_iso_date(from) || !is_iso_date(to) {
        return error_response(StatusCode::BAD_REQUEST, "Неверный формат даты");
    }

    let data = state.market_data().get_benchmark_returns(from, to).await;
    (StatusCode::OK, Json(data)).into_response()
}

/// Matches Next's `^\d{4}-\d{2}-\d{2}$` shape check and additionally rejects
/// calendar-invalid dates (the SPA always sends valid ISO dates, so this only
/// tightens the contract).
fn is_iso_date(value: &str) -> bool {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
}

fn error_response(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}
