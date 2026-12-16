mod support;

use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::json;
use support::TestHarness;

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[allow(clippy::needless_pass_by_value)]
fn seed_document(document: serde_json::Value) -> serde_json::Value {
    json!({ "schemaVersion": 1, "baseRevision": 0, "document": document })
}

#[tokio::test]
async fn full_backup_returns_v2_snapshot() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document(json!({
            "id": "default",
            "version": 1,
            "title": "Основной",
            "taxProfile": { "annualIncome": 3_000_000, "taxYear": 2027 }
        })))
        .await
        .assert_status_ok();

    server
        .post("/api/v1/statements")
        .add_header("Authorization", bearer(&token))
        .json(&json!({ "fileName": "one.csv", "content": "a,b\n1,2\n" }))
        .await
        .assert_status(StatusCode::CREATED);

    let full = server
        .get("/api/v1/backup/full")
        .add_header("Authorization", bearer(&token))
        .await;
    full.assert_status_ok();
    let body = full.json::<serde_json::Value>();
    assert_eq!(body["formatVersion"], 2);
    assert_eq!(body["activePortfolioId"], "default");
    assert_eq!(body["portfolios"].as_array().unwrap().len(), 1);
    assert_eq!(body["portfolios"][0]["title"], "Основной");
    assert_eq!(
        body["portfolios"][0]["taxProfile"]["annualIncome"],
        3_000_000
    );
    let statements = body["statements"].as_array().unwrap();
    assert_eq!(statements.len(), 1);
    assert_eq!(statements[0]["fileName"], "one.csv");
    assert_eq!(statements[0]["content"], "a,b\n1,2\n");
}

#[tokio::test]
async fn push_backup_merges_without_wiping_tax_profile_or_statements() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document(json!({
            "id": "default",
            "version": 1,
            "title": "Основной",
            "taxProfile": { "annualIncome": 3_000_000, "taxYear": 2027 },
            "brokerAccounts": [{ "id": "acct", "fileName": "a.html" }]
        })))
        .await
        .assert_status_ok();

    server
        .post("/api/v1/statements")
        .add_header("Authorization", bearer(&token))
        .json(&json!({ "fileName": "keep.csv", "content": "x\n1\n" }))
        .await
        .assert_status(StatusCode::CREATED);

    // «Чужой» браузер: документ без налогового профиля, пустые массивы, без выписок.
    let push = json!({
        "formatVersion": 1,
        "exportedAt": "2026-12-16T00:00:00.000Z",
        "portfolio": {
            "id": "default",
            "version": 1,
            "title": "Основной",
            "brokerAccounts": [],
            "brokerSnapshots": [],
            "debtBalanceHistory": [],
            "forecastPlans": [],
            "customAssets": { "items": [], "otherDebts": [] },
            "brokerReport": null,
            "lastBrokerFileName": ""
        },
        "statements": []
    });
    server
        .post("/api/v1/backup")
        .add_header("Authorization", bearer(&token))
        .json(&push)
        .await
        .assert_status_ok();

    let portfolio = server
        .get("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .await;
    portfolio.assert_status_ok();
    let document = portfolio.json::<serde_json::Value>()["document"].clone();
    assert_eq!(document["taxProfile"]["annualIncome"], 3_000_000);
    assert_eq!(document["taxProfile"]["taxYear"], 2027);
    assert_eq!(document["brokerAccounts"].as_array().unwrap().len(), 1);

    let list = server
        .get("/api/v1/statements")
        .add_header("Authorization", bearer(&token))
        .await;
    list.assert_status_ok();
    let names: Vec<String> = list.json::<serde_json::Value>()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["fileName"].as_str().unwrap().to_owned())
        .collect();
    assert!(names.contains(&"keep.csv".to_owned()));
}

#[tokio::test]
async fn import_backup_restores_portfolio_and_replaces_statements() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document(
            json!({ "id": "default", "version": 1, "title": "Старый" }),
        ))
        .await
        .assert_status_ok();
    server
        .post("/api/v1/statements")
        .add_header("Authorization", bearer(&token))
        .json(&json!({ "fileName": "old.csv", "content": "old\n" }))
        .await
        .assert_status(StatusCode::CREATED);

    let full = json!({
        "formatVersion": 2,
        "exportedAt": "2026-12-16T00:00:00.000Z",
        "activePortfolioId": "default",
        "portfolios": [{
            "id": "default",
            "version": 1,
            "title": "Восстановленный",
            "taxProfile": { "annualIncome": 5_000_000, "taxYear": 2027 }
        }],
        "statements": [{ "fileName": "restored.csv", "content": "r\n1\n" }]
    });
    let response = server
        .post("/api/v1/backup/import")
        .add_header("Authorization", bearer(&token))
        .json(&full)
        .await;
    response.assert_status_ok();
    let body = response.json::<serde_json::Value>();
    assert_eq!(body["ok"], true);
    assert_eq!(body["portfolios"], 1);
    assert_eq!(body["statements"], 1);

    let portfolio = server
        .get("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .await;
    let document = portfolio.json::<serde_json::Value>()["document"].clone();
    assert_eq!(document["title"], "Восстановленный");
    assert_eq!(document["taxProfile"]["annualIncome"], 5_000_000);

    let list = server
        .get("/api/v1/statements")
        .add_header("Authorization", bearer(&token))
        .await;
    let names: Vec<String> = list.json::<serde_json::Value>()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["fileName"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, vec!["restored.csv".to_owned()]);
}

#[tokio::test]
async fn import_backup_keeps_existing_tax_profile_when_incoming_empty() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document(json!({
            "id": "default",
            "version": 1,
            "title": "Старый",
            "taxProfile": { "annualIncome": 3_000_000, "taxYear": 2027 }
        })))
        .await
        .assert_status_ok();

    let full = json!({
        "formatVersion": 2,
        "exportedAt": "2026-12-16T00:00:00.000Z",
        "activePortfolioId": "default",
        "portfolios": [{ "id": "default", "version": 1, "title": "Без налога" }],
        "statements": []
    });
    server
        .post("/api/v1/backup/import")
        .add_header("Authorization", bearer(&token))
        .json(&full)
        .await
        .assert_status_ok();

    let portfolio = server
        .get("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .await;
    let document = portfolio.json::<serde_json::Value>()["document"].clone();
    assert_eq!(document["title"], "Без налога");
    assert_eq!(document["taxProfile"]["annualIncome"], 3_000_000);
    assert_eq!(document["taxProfile"]["taxYear"], 2027);
}

#[tokio::test]
async fn import_backup_rejects_incomplete_v2() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    server
        .post("/api/v1/backup/import")
        .add_header("Authorization", bearer(&token))
        .json(&json!({ "formatVersion": 2, "exportedAt": "2026-12-16T00:00:00.000Z" }))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn backup_routes_require_authentication() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    server
        .get("/api/v1/backup/full")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .post("/api/v1/backup")
        .json(&json!({ "formatVersion": 1, "exportedAt": "x", "portfolio": { "version": 1 }, "statements": [] }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .post("/api/v1/backup/import")
        .json(&json!({ "formatVersion": 2 }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}
