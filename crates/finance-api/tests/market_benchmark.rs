//! Integration tests for `GET /api/v1/market-benchmark`.
//!
//! Source HTTP is mocked with wiremock (no real network); cache behavior is
//! exercised against a tempdir.

mod support;

use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::json;
use support::TestHarness;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

use finance_api::market_data::MarketDataService;

const FROM: &str = "2026-01-15";
const TO: &str = "2026-02-15";

fn candles_body() -> serde_json::Value {
    json!({
        "candles": {
            "columns": ["open", "close", "high", "low", "value", "volume", "begin", "end"],
            "data": [
                ["100", "100.0", "101", "99", "1000", "100", "2026-01-10 10:00:00", "2026-01-10 18:00:00"],
                ["110", "110.0", "111", "109", "1100", "110", "2026-02-20 10:00:00", "2026-02-20 18:00:00"]
            ]
        }
    })
}

fn cbr_body(date: &str, usd: f64, eur: f64, cny: f64) -> serde_json::Value {
    json!({
        "Date": format!("{date}T11:30:00+03:00"),
        "Valute": {
            "R01235": { "CharCode": "USD", "Value": usd, "Nominal": 1 },
            "R01239": { "CharCode": "EUR", "Value": eur, "Nominal": 1 },
            "R01375": { "CharCode": "CNY", "Value": cny, "Nominal": 1 }
        }
    })
}

async fn mount_sources(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/iss/engines/stock/markets/index/securities/[^/]+/candles\.json$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(candles_body()))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/archive/2026/01/15/daily_json.js"))
        .respond_with(ResponseTemplate::new(200).set_body_json(cbr_body(
            "2026-01-15",
            90.0,
            100.0,
            12.5,
        )))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/archive/2026/02/15/daily_json.js"))
        .respond_with(ResponseTemplate::new(200).set_body_json(cbr_body(
            "2026-02-15",
            99.0,
            95.0,
            13.75,
        )))
        .mount(server)
        .await;
}

async fn request_counts(server: &MockServer) -> (usize, usize) {
    let requests = server.received_requests().await.unwrap();
    let moex = requests
        .iter()
        .filter(|r| r.url.path().contains("candles.json"))
        .count();
    let cbr = requests
        .iter()
        .filter(|r| r.url.path().contains("daily_json.js"))
        .count();
    (moex, cbr)
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

#[tokio::test]
async fn benchmark_returns_match_next_contract() {
    let server = MockServer::start().await;
    mount_sources(&server).await;
    let dir = tempfile::tempdir().unwrap();

    let service = MarketDataService::new_with_bases(
        &server.uri(),
        &server.uri(),
        vec![dir.path().to_path_buf()],
    );
    let response = service.get_benchmark_returns(FROM, TO).await;

    assert_eq!(response.from_date, FROM);
    assert_eq!(response.to_date, TO);
    assert!(!response.cached_at.is_empty());
    assert_eq!(response.rows.len(), 17, "14 MOEX + 3 CBR rows");

    // MOEX rows all share the same mocked series -> +10%.
    assert_eq!(response.rows[0].id, "IMOEX");
    assert_eq!(
        response.rows[0].group,
        finance_api::market_data::BenchmarkGroup::Core
    );
    assert_close(response.rows[0].return_pct.unwrap(), 10.0);
    assert_eq!(response.rows[13].id, "RGBI");
    assert_eq!(
        response.rows[13].group,
        finance_api::market_data::BenchmarkGroup::Bonds
    );

    // CBR rows: USD +10%, EUR -5%, CNY +10%.
    assert_eq!(response.rows[14].id, "USD");
    assert_close(response.rows[14].return_pct.unwrap(), 10.0);
    assert_eq!(response.rows[15].id, "EUR");
    assert_close(response.rows[15].return_pct.unwrap(), -5.0);
    assert_eq!(response.rows[16].id, "CNY");
    assert_close(response.rows[16].return_pct.unwrap(), 10.0);

    // The wire contract is camelCase, matching the SPA's expectations.
    let value = serde_json::to_value(&response).unwrap();
    assert!(value.get("fromDate").is_some());
    assert!(value.get("toDate").is_some());
    assert!(value.get("cachedAt").is_some());
    assert!(value["rows"][0].get("returnPct").is_some());
    assert!(value["rows"][0].get("group").is_some());

    let (moex, cbr) = request_counts(&server).await;
    assert_eq!(moex, 14);
    assert_eq!(cbr, 2);
}

#[tokio::test]
async fn benchmark_cache_skips_refetch_within_same_day() {
    let server = MockServer::start().await;
    mount_sources(&server).await;
    let dir = tempfile::tempdir().unwrap();

    let first = MarketDataService::new_with_bases(
        &server.uri(),
        &server.uri(),
        vec![dir.path().to_path_buf()],
    );
    let _ = first.get_benchmark_returns(FROM, TO).await;
    let (moex_after_first, cbr_after_first) = request_counts(&server).await;
    assert_eq!(moex_after_first, 14);
    assert_eq!(cbr_after_first, 2);

    // A fresh service reading the same disk cache must not hit the network.
    let second = MarketDataService::new_with_bases(
        &server.uri(),
        &server.uri(),
        vec![dir.path().to_path_buf()],
    );
    let again = second.get_benchmark_returns(FROM, TO).await;
    assert_eq!(again.rows.len(), 17);

    let (moex_after_second, cbr_after_second) = request_counts(&server).await;
    assert_eq!(moex_after_second, 14, "no additional MOEX requests");
    assert_eq!(cbr_after_second, 2, "no additional CBR requests");
}

#[tokio::test]
async fn benchmark_route_enforces_auth_and_validates_params() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();

    // Behind the session layer.
    server
        .get("/api/v1/market-benchmark")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    let missing = server
        .get("/api/v1/market-benchmark")
        .add_header("Authorization", format!("Bearer {token}"))
        .await;
    missing.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        missing.json::<serde_json::Value>()["error"],
        "Укажите параметры from и to (YYYY-MM-DD)"
    );

    let bad_format = server
        .get("/api/v1/market-benchmark?from=2026-01-01&to=not-a-date")
        .add_header("Authorization", format!("Bearer {token}"))
        .await;
    bad_format.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        bad_format.json::<serde_json::Value>()["error"],
        "Неверный формат даты"
    );
}
