//! Market benchmark data: MOEX indices + CBR FX rates with a daily disk cache.
//!
//! Rust port of the Next.js `app/api/market-benchmark/route.ts` + the
//! `lib/market-data/*` service it delegates to.

mod cache;
mod cbr;
mod moex;

use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{Months, NaiveDate};
use serde::Serialize;
use tokio::task::JoinSet;

pub use cache::{is_cache_fresh, CacheStore, MarketDataCacheFile};
pub use cbr::{fx_return_pct, CbrDailyRates};
pub use moex::{merge_closes, return_pct_from_closes, DailyClose};

pub const DEFAULT_MOEX_BASE: &str = "https://iss.moex.com";
pub const DEFAULT_CBR_BASE: &str = "https://www.cbr-xml-daily.ru";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Coerces a JSON number that may arrive as a string (e.g. `"12,5"` from CBR)
/// into an `f64`. Returns `None` for anything non-numeric.
pub(crate) fn json_number(value: &serde_json::Value) -> Option<f64> {
    match value {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BenchmarkGroup {
    Core,
    Sector,
    Bonds,
    Fx,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BenchmarkSource {
    Moex,
    Cbr,
}

#[derive(Clone, Copy, Debug)]
pub struct BenchmarkDefinition {
    pub id: &'static str,
    pub label: &'static str,
    pub group: BenchmarkGroup,
    pub source: BenchmarkSource,
    pub currency_code: Option<&'static str>,
}

pub const MOEX_BENCHMARKS: &[BenchmarkDefinition] = &[
    BenchmarkDefinition {
        id: "IMOEX",
        label: "Индекс МосБиржи",
        group: BenchmarkGroup::Core,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEX10",
        label: "MOEX 10",
        group: BenchmarkGroup::Core,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXBC",
        label: "Голубые фишки",
        group: BenchmarkGroup::Core,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "RTSI",
        label: "Индекс RTS",
        group: BenchmarkGroup::Core,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXOG",
        label: "Нефть и газ",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXFN",
        label: "Финансы",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXMM",
        label: "Металлы и добыча",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXIT",
        label: "IT",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXCN",
        label: "Потребительский",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXCH",
        label: "Химия и нефтехимия",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXEU",
        label: "Электроэнергетика",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXTL",
        label: "Транспорт",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "MOEXRE",
        label: "Недвижимость",
        group: BenchmarkGroup::Sector,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
    BenchmarkDefinition {
        id: "RGBI",
        label: "Гособлигации (RGBI)",
        group: BenchmarkGroup::Bonds,
        source: BenchmarkSource::Moex,
        currency_code: None,
    },
];

pub const CBR_BENCHMARKS: &[BenchmarkDefinition] = &[
    BenchmarkDefinition {
        id: "USD",
        label: "USD/RUB (ЦБ)",
        group: BenchmarkGroup::Fx,
        source: BenchmarkSource::Cbr,
        currency_code: Some("USD"),
    },
    BenchmarkDefinition {
        id: "EUR",
        label: "EUR/RUB (ЦБ)",
        group: BenchmarkGroup::Fx,
        source: BenchmarkSource::Cbr,
        currency_code: Some("EUR"),
    },
    BenchmarkDefinition {
        id: "CNY",
        label: "CNY/RUB (ЦБ)",
        group: BenchmarkGroup::Fx,
        source: BenchmarkSource::Cbr,
        currency_code: Some("CNY"),
    },
];

/// The JSON contract the SPA (`components/investments/benchmark-comparison-panel.tsx`)
/// expects, field-for-field.
#[derive(Debug, Serialize)]
pub struct MarketBenchmarkResponse {
    #[serde(rename = "fromDate")]
    pub from_date: String,
    #[serde(rename = "toDate")]
    pub to_date: String,
    #[serde(rename = "cachedAt")]
    pub cached_at: String,
    pub rows: Vec<BenchmarkRow>,
}

#[derive(Debug, Serialize)]
pub struct BenchmarkRow {
    pub id: String,
    pub label: String,
    pub group: BenchmarkGroup,
    #[serde(rename = "returnPct")]
    pub return_pct: Option<f64>,
}

#[derive(Clone)]
pub struct MarketDataService {
    client: reqwest::Client,
    moex_base: String,
    cbr_base: String,
    cache: CacheStore,
}

impl MarketDataService {
    /// Production constructor: `MARKET_CACHE_DIR` (if set) then `data_dir` are
    /// the cache candidates, mirroring Next's candidate-dir resolution.
    pub fn new(data_dir: &Path) -> Self {
        let mut dirs = Vec::new();
        if let Ok(dir) = env::var("MARKET_CACHE_DIR") {
            if !dir.is_empty() {
                dirs.push(PathBuf::from(dir));
            }
        }
        dirs.push(data_dir.to_path_buf());
        Self::new_with_bases(DEFAULT_MOEX_BASE, DEFAULT_CBR_BASE, dirs)
    }

    pub fn new_with_bases(moex_base: &str, cbr_base: &str, cache_dirs: Vec<PathBuf>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_else(|error| {
                tracing::warn!(error = %error, "falling back to default market-data HTTP client");
                reqwest::Client::new()
            });
        Self {
            client,
            moex_base: moex_base.trim_end_matches('/').to_owned(),
            cbr_base: cbr_base.trim_end_matches('/').to_owned(),
            cache: CacheStore::new(cache_dirs),
        }
    }

    /// Returns benchmark rows for `[from, to]`. Per-source failures degrade to a
    /// `null` return (never an error), matching the Next service exactly.
    pub async fn get_benchmark_returns(&self, from: &str, to: &str) -> MarketBenchmarkResponse {
        let existing = self.cache.read();
        let mut cache = if is_cache_fresh(existing.as_ref()) {
            existing.expect("fresh implies Some")
        } else {
            MarketDataCacheFile::new_today()
        };

        let mut rows: Vec<BenchmarkRow> =
            Vec::with_capacity(MOEX_BENCHMARKS.len() + CBR_BENCHMARKS.len());

        let moex_results = self.fetch_all_moex(&mut cache, from, to).await;
        for bench in MOEX_BENCHMARKS {
            let return_pct = moex_results
                .get(bench.id)
                .and_then(|series| series.as_ref())
                .and_then(|series| return_pct_from_closes(series, from, to));
            rows.push(BenchmarkRow {
                id: bench.id.to_owned(),
                label: bench.label.to_owned(),
                group: bench.group,
                return_pct,
            });
        }

        let start_rates = self.ensure_fx_rates(&mut cache, from).await;
        let end_rates = self.ensure_fx_rates(&mut cache, to).await;
        for bench in CBR_BENCHMARKS {
            let code = bench.currency_code.unwrap_or(bench.id);
            rows.push(BenchmarkRow {
                id: bench.id.to_owned(),
                label: bench.label.to_owned(),
                group: bench.group,
                return_pct: fx_return_pct(
                    start_rates.get(code).copied(),
                    end_rates.get(code).copied(),
                ),
            });
        }

        rows.sort_by_key(|row| benchmark_order(&row.id));

        let cached_at = cache.fetched_at.clone();
        self.cache.write(cache);

        MarketBenchmarkResponse {
            from_date: from.to_owned(),
            to_date: to.to_owned(),
            cached_at,
            rows,
        }
    }

    /// Fetches every MOEX series concurrently (like Next's `Promise.all`) and
    /// stores successful series back into the cache.
    async fn fetch_all_moex(
        &self,
        cache: &mut MarketDataCacheFile,
        from: &str,
        to: &str,
    ) -> HashMap<String, Option<Vec<DailyClose>>> {
        let mut tasks = JoinSet::new();
        for bench in MOEX_BENCHMARKS {
            let client = self.client.clone();
            let base = self.moex_base.clone();
            let secid = bench.id.to_owned();
            let from = from.to_owned();
            let to = to.to_owned();
            let existing = cache.indices.get(bench.id).cloned().unwrap_or_default();
            tasks.spawn(async move {
                (
                    secid.clone(),
                    ensure_index_series(&client, &base, &secid, &from, &to, existing).await,
                )
            });
        }

        let mut results: HashMap<String, Option<Vec<DailyClose>>> = HashMap::new();
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((secid, Ok(series))) => {
                    cache.indices.insert(secid.clone(), series.clone());
                    results.insert(secid, Some(series));
                }
                Ok((secid, Err(_))) => {
                    results.insert(secid, None);
                }
                Err(_) => {}
            }
        }
        results
    }

    async fn ensure_fx_rates(
        &self,
        cache: &mut MarketDataCacheFile,
        date_iso: &str,
    ) -> HashMap<String, f64> {
        if let Some(rates) = cache.fx_dates.get(date_iso) {
            return rates.clone();
        }

        let Some(parsed) = cbr::fetch_rates_on_date(&self.client, &self.cbr_base, date_iso).await
        else {
            return HashMap::new();
        };

        cache
            .fx_dates
            .insert(parsed.date.clone(), parsed.rates.clone());
        if parsed.date != date_iso {
            cache
                .fx_dates
                .insert(date_iso.to_owned(), parsed.rates.clone());
        }
        parsed.rates
    }
}

fn benchmark_order(id: &str) -> usize {
    MOEX_BENCHMARKS
        .iter()
        .chain(CBR_BENCHMARKS)
        .position(|b| b.id == id)
        .unwrap_or(usize::MAX)
}

/// Returns the cached series when it already covers `[from, till]`, otherwise
/// fetches from MOEX and merges. Mirrors `ensureIndexSeries` in the Next service.
async fn ensure_index_series(
    client: &reqwest::Client,
    base: &str,
    secid: &str,
    from: &str,
    till: &str,
    existing: Vec<DailyClose>,
) -> Result<Vec<DailyClose>, String> {
    let merged = merge_closes(&existing, &[]);
    let min_date = merged
        .first()
        .map(|p| p.date.clone())
        .unwrap_or_else(|| from.to_owned());
    let max_date = merged
        .last()
        .map(|p| p.date.clone())
        .unwrap_or_else(|| till.to_owned());

    if min_date.as_str() <= from && max_date.as_str() >= till && !merged.is_empty() {
        return Ok(merged);
    }

    let fetch_from = if min_date.as_str() < from {
        min_date
    } else {
        default_history_from(till)
    };

    let fetched = moex::fetch_index_closes(client, base, secid, &fetch_from, till).await?;
    Ok(merge_closes(&existing, &fetched))
}

fn default_history_from(till: &str) -> String {
    NaiveDate::parse_from_str(till, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.checked_sub_months(Months::new(12)))
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| till.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_matches_next_contract() {
        assert_eq!(MOEX_BENCHMARKS.len(), 14);
        assert_eq!(CBR_BENCHMARKS.len(), 3);
        assert_eq!(MOEX_BENCHMARKS[0].id, "IMOEX");
        assert_eq!(MOEX_BENCHMARKS[13].id, "RGBI");
        assert_eq!(CBR_BENCHMARKS[0].id, "USD");
        assert_eq!(CBR_BENCHMARKS[2].id, "CNY");

        // IDs must be unique across the full ordering.
        let mut ids: Vec<&str> = MOEX_BENCHMARKS
            .iter()
            .chain(CBR_BENCHMARKS)
            .map(|b| b.id)
            .collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len());
    }

    #[test]
    fn benchmark_order_ranks_moex_before_cbr() {
        assert!(benchmark_order("IMOEX") < benchmark_order("USD"));
        assert!(benchmark_order("RGBI") < benchmark_order("USD"));
        assert!(benchmark_order("USD") < benchmark_order("EUR"));
        assert_eq!(benchmark_order("unknown"), usize::MAX);
    }

    #[test]
    fn default_history_from_subtracts_one_year() {
        assert_eq!(default_history_from("2026-02-15"), "2025-02-15");
        // Leap day clamps to the previous month's end.
        assert_eq!(default_history_from("2024-02-29"), "2023-02-28");
    }
}
