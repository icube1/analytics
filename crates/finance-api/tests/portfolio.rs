mod support;

use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::{json, Value};
use support::TestHarness;

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[allow(clippy::needless_pass_by_value)]
fn seed_document(document: Value) -> Value {
    json!({ "schemaVersion": 1, "baseRevision": 0, "document": document })
}

#[allow(clippy::needless_pass_by_value)]
fn seed_document_at(document: Value, base_revision: i64) -> Value {
    json!({ "schemaVersion": 1, "baseRevision": base_revision, "document": document })
}

#[tokio::test]
async fn create_list_get_put_delete_roundtrip() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    // GET default auto-creates an empty document.
    let got = server
        .get("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .await;
    got.assert_status_ok();
    assert_eq!(got.json::<Value>()["revision"], 0);

    // Create a second portfolio.
    let created = server
        .post("/api/v1/portfolio/list")
        .add_header("Authorization", bearer(&token))
        .json(&json!({ "id": "second", "title": "Второй", "groupId": "g1" }))
        .await;
    created.assert_status(StatusCode::CREATED);
    assert_eq!(created.json::<Value>()["id"], "second");
    assert_eq!(created.json::<Value>()["title"], "Второй");

    // Duplicate create → 409.
    server
        .post("/api/v1/portfolio/list")
        .add_header("Authorization", bearer(&token))
        .json(&json!({ "id": "second" }))
        .await
        .assert_status(StatusCode::CONFLICT);

    // List returns both portfolios, sorted by id.
    let list = server
        .get("/api/v1/portfolio/list")
        .add_header("Authorization", bearer(&token))
        .await;
    list.assert_status_ok();
    let portfolios = list.json::<Value>()["portfolios"].clone();
    let ids: Vec<String> = portfolios
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, vec!["default".to_owned(), "second".to_owned()]);
    let second = portfolios
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "second")
        .unwrap();
    assert_eq!(second["title"], "Второй");
    assert_eq!(second["groupId"], "g1");
    assert_eq!(second["accounts"], 0);

    // PUT the second portfolio.
    server
        .put("/api/v1/portfolio?id=second")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document_at(
            json!({ "id": "second", "version": 1, "title": "Второй (обн.)", "brokerAccounts": [{"id": "a1", "contract": "C1"}] }),
            1,
        ))
        .await
        .assert_status_ok();

    let got = server
        .get("/api/v1/portfolio?id=second")
        .add_header("Authorization", bearer(&token))
        .await;
    got.assert_status_ok();
    assert_eq!(got.json::<Value>()["document"]["title"], "Второй (обн.)");
    assert_eq!(
        got.json::<Value>()["document"]["brokerAccounts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // DELETE the second portfolio.
    server
        .delete("/api/v1/portfolio?id=second")
        .add_header("Authorization", bearer(&token))
        .await
        .assert_status_ok();

    // It is gone from the list.
    let list = server
        .get("/api/v1/portfolio/list")
        .add_header("Authorization", bearer(&token))
        .await;
    let ids: Vec<String> = list.json::<Value>()["portfolios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, vec!["default".to_owned()]);
}

#[tokio::test]
async fn delete_guards_default_and_last_portfolio() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    // Deleting the default portfolio is refused.
    server
        .delete("/api/v1/portfolio?id=default")
        .add_header("Authorization", bearer(&token))
        .await
        .assert_status(StatusCode::BAD_REQUEST);

    // Deleting a missing portfolio → 404.
    server
        .delete("/api/v1/portfolio?id=nope")
        .add_header("Authorization", bearer(&token))
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn put_merges_without_wiping_server_data() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    let full = json!({
        "id": "default",
        "version": 1,
        "title": "Основной",
        "taxProfile": { "annualIncome": 3_000_000, "taxYear": 2027 },
        "brokerAccounts": [{ "id": "acct", "contract": "ABC", "report": { "contract": "ABC" } }],
        "customAssets": { "items": [{ "id": "x", "value": 100 }], "otherDebts": [] },
        "compoundParams": { "initialCapital": 100_000 },
        "brokerSnapshots": [{ "id": "snap" }]
    });
    server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document(full))
        .await
        .assert_status_ok();

    // A "fresh browser" PUT: empty accounts/assets, no taxProfile, no snapshots.
    let empty = json!({
        "version": 1,
        "brokerAccounts": [],
        "customAssets": { "items": [], "otherDebts": [] },
        "removedAccountIds": []
    });
    server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document_at(empty, 1))
        .await
        .assert_status_ok();

    let document = server
        .get("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .await
        .json::<Value>()["document"]
        .clone();

    assert_eq!(document["taxProfile"]["annualIncome"], 3_000_000);
    assert_eq!(document["brokerAccounts"].as_array().unwrap().len(), 1);
    assert_eq!(
        document["customAssets"]["items"].as_array().unwrap().len(),
        1
    );
    assert_eq!(document["compoundParams"]["initialCapital"], 100_000);
}

#[tokio::test]
async fn put_removes_account_via_removed_account_ids() {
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
            "brokerAccounts": [
                { "id": "keep", "contract": "KEEP" },
                { "id": "drop", "contract": "DROP" }
            ]
        })))
        .await
        .assert_status_ok();

    server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document_at(
            json!({ "version": 1, "removedAccountIds": ["drop"] }),
            1,
        ))
        .await
        .assert_status_ok();

    let document = server
        .get("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .await
        .json::<Value>()["document"]
        .clone();
    let accounts = document["brokerAccounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["contract"], "KEEP");
}

#[tokio::test]
async fn account_delete_endpoint_removes_account() {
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
            "brokerAccounts": [
                { "id": "keep", "contract": "KEEP", "report": { "contract": "KEEP", "assetsStart": 100, "assetsEnd": 200 } },
                { "id": "drop", "contract": "DROP", "report": { "contract": "DROP", "assetsStart": 50, "assetsEnd": 60 } }
            ]
        })))
        .await
        .assert_status_ok();

    let removed = server
        .delete("/api/v1/portfolio/account?portfolio=default&account=DROP")
        .add_header("Authorization", bearer(&token))
        .await;
    removed.assert_status_ok();
    assert_eq!(removed.json::<Value>()["removed"], 1);
    assert_eq!(removed.json::<Value>()["accounts"], 1);

    let document = server
        .get("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .await
        .json::<Value>()["document"]
        .clone();
    let accounts = document["brokerAccounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["contract"], "KEEP");
    // brokerReport recomputed from the remaining account.
    assert_eq!(document["brokerReport"]["contract"], "KEEP");
}

#[tokio::test]
async fn summary_combines_all_portfolios() {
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
            "brokerAccounts": [{
                "id": "a", "contract": "A",
                "report": {
                    "contract": "A",
                    "assetsStart": 100, "assetsEnd": 200,
                    "securitiesStart": 50, "securitiesEnd": 60,
                    "cashStart": 10, "cashEnd": 20,
                    "periodStart": "01.01.2026", "periodEnd": "31.01.2026",
                    "createdAt": "31.01.2026",
                    "investor": "Иванов",
                    "securities": [{ "isin": "RU000", "quantityStart": 10, "quantityEnd": 10, "valueStart": 100, "valueEnd": 100, "valueChange": 0 }],
                    "cash": [{ "currency": "RUB", "start": 10, "end": 20, "change": 10 }],
                    "trades": [{ "id": "t1" }],
                    "cashFlows": [{ "id": "f1" }]
                }
            }]
        })))
        .await
        .assert_status_ok();

    server
        .post("/api/v1/portfolio/list")
        .add_header("Authorization", bearer(&token))
        .json(&json!({ "id": "second", "title": "Второй" }))
        .await
        .assert_status(StatusCode::CREATED);

    server
        .put("/api/v1/portfolio?id=second")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document_at(
            json!({
                "id": "second",
                "version": 1,
                "brokerAccounts": [{
                    "id": "b", "contract": "B",
                    "report": {
                        "contract": "B",
                        "assetsStart": 50, "assetsEnd": 60,
                        "securitiesStart": 25, "securitiesEnd": 30,
                        "cashStart": 5, "cashEnd": 10,
                        "periodStart": "01.02.2026", "periodEnd": "28.02.2026",
                        "createdAt": "28.02.2026",
                        "investor": "Иванов",
                        "securities": [{ "isin": "RU000", "quantityStart": 5, "quantityEnd": 5, "valueStart": 50, "valueEnd": 50, "valueChange": 0 }],
                        "cash": [{ "currency": "RUB", "start": 5, "end": 10, "change": 5 }],
                        "trades": [{ "id": "t2" }],
                        "cashFlows": [{ "id": "f2" }]
                    }
                }]
            }),
            1,
        ))
        .await
        .assert_status_ok();

    let summary = server
        .get("/api/v1/portfolio/summary")
        .add_header("Authorization", bearer(&token))
        .await;
    summary.assert_status_ok();
    let body = summary.json::<Value>();

    // Full list of summaries (unfiltered).
    assert_eq!(body["portfolios"].as_array().unwrap().len(), 2);

    let combined = &body["summary"];
    assert_eq!(combined["id"], "summary");
    assert_eq!(combined["brokerAccounts"].as_array().unwrap().len(), 2);
    assert_eq!(combined["taxProfile"]["annualIncome"], 3_000_000);
    assert_eq!(combined["brokerReport"]["contract"], "A + B");
    assert_eq!(combined["brokerReport"]["assetsStart"], 150);
    assert_eq!(combined["brokerReport"]["assetsEnd"], 260);
    assert_eq!(
        combined["brokerReport"]["securities"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        combined["brokerReport"]["securities"][0]["quantityStart"],
        15
    );
    assert_eq!(
        combined["brokerReport"]["trades"].as_array().unwrap().len(),
        2
    );
}

#[tokio::test]
async fn portfolio_routes_require_authentication() {
    let harness = TestHarness::new().await;
    let server = TestServer::new(harness.app()).unwrap();
    server
        .get("/api/v1/portfolio/list")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .get("/api/v1/portfolio/summary")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .post("/api/v1/portfolio/list")
        .json(&json!({ "id": "x" }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .delete("/api/v1/portfolio/account?portfolio=default&account=a")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn put_accepts_payloads_above_axum_default_extractor_limit() {
    let harness = TestHarness::new_with_max_request_bytes(8 * 1024 * 1024).await;
    let server = TestServer::new(harness.app()).unwrap();
    let token = harness
        .login_bearer(&harness.email_a, &harness.password_a)
        .await;

    // 3 MiB padding: above axum's built-in 2 MiB Json extractor limit, below
    // max_request_bytes. Large browser pushes must go through, not 413/502.
    let doc = json!({ "padding": "x".repeat(3 * 1024 * 1024) });
    let response = server
        .put("/api/v1/portfolio")
        .add_header("Authorization", bearer(&token))
        .json(&seed_document(doc))
        .await;
    response.assert_status_ok();
}
