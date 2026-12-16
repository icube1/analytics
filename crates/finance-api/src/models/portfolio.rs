use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PORTFOLIO_SCHEMA_VERSION: i64 = 1;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioSyncResponse {
    pub schema_version: i64,
    pub revision: i64,
    pub household_id: String,
    pub document: Value,
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioSyncRequest {
    pub schema_version: i64,
    pub base_revision: i64,
    pub document: Value,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

impl PortfolioSyncRequest {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != PORTFOLIO_SCHEMA_VERSION {
            return Err(format!(
                "unsupported schema version {}",
                self.schema_version
            ));
        }
        if self.base_revision < 0 {
            return Err("base_revision must be non-negative".to_owned());
        }
        if !self.document.is_object() {
            return Err("document must be a JSON object".to_owned());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioSummary {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub updated_at: String,
    pub accounts: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioListResponse {
    pub portfolios: Vec<PortfolioSummary>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePortfolioRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub group_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioSummaryResponse {
    pub portfolios: Vec<PortfolioSummary>,
    pub summary: Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDeleteResponse {
    pub ok: bool,
    pub portfolio_id: String,
    pub removed: usize,
    pub accounts: usize,
}
