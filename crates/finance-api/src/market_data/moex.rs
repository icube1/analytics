//! MOEX ISS candles client + normalization. Port of `lib/market-data/moex-client.ts`.

use serde::{Deserialize, Serialize};

use crate::market_data::json_number;

/// One daily close point (date is `YYYY-MM-DD`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DailyClose {
    pub date: String,
    pub close: f64,
}

#[derive(Debug, Deserialize)]
pub struct MoexCandlesResponse {
    #[serde(default)]
    pub candles: Option<MoexCandles>,
}

#[derive(Debug, Deserialize)]
pub struct MoexCandles {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub data: Vec<Vec<serde_json::Value>>,
}

/// Fetches daily candles for a MOEX index security. `from`/`till` are `YYYY-MM-DD`.
pub async fn fetch_index_closes(
    client: &reqwest::Client,
    base: &str,
    secid: &str,
    from: &str,
    till: &str,
) -> Result<Vec<DailyClose>, String> {
    let url = format!(
        "{base}/iss/engines/stock/markets/index/securities/{secid}/candles.json?from={from}&till={till}&interval=24"
    );
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("MOEX {secid}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("MOEX {secid}: HTTP {}", response.status().as_u16()));
    }
    let json: MoexCandlesResponse = response
        .json()
        .await
        .map_err(|e| format!("MOEX {secid}: invalid json: {e}"))?;
    Ok(parse_candles(json))
}

/// Extracts `DailyClose` points from a raw candles response, matching the Next
/// normalizer: look up `close` and `begin` by column name, slice the begin
/// timestamp to its date part, and drop non-finite / non-positive closes.
pub fn parse_candles(json: MoexCandlesResponse) -> Vec<DailyClose> {
    let Some(candles) = json.candles else {
        return Vec::new();
    };
    let close_index = candles.columns.iter().position(|c| c == "close");
    let begin_index = candles.columns.iter().position(|c| c == "begin");
    let (Some(close_index), Some(begin_index)) = (close_index, begin_index) else {
        return Vec::new();
    };

    candles
        .data
        .iter()
        .filter_map(|row| {
            let date = parse_moex_date(row.get(begin_index)?.as_str()?);
            let close = json_number(row.get(close_index)?)?;
            (close.is_finite() && close > 0.0).then_some(DailyClose { date, close })
        })
        .collect()
}

fn parse_moex_date(value: &str) -> String {
    value.chars().take(10).collect()
}

/// Percent change between the close on-or-before `from_date` and the close
/// on-or-after `to_date`, or `None` when the series cannot produce a start/end.
pub fn return_pct_from_closes(
    closes: &[DailyClose],
    from_date: &str,
    to_date: &str,
) -> Option<f64> {
    if closes.is_empty() {
        return None;
    }

    let mut sorted = closes.to_vec();
    sorted.sort_by(|a, b| a.date.cmp(&b.date));
    let start = pick_close_on_or_before(&sorted, from_date);
    let end = pick_close_on_or_after(&sorted, to_date);

    let (Some(start), Some(end)) = (start, end) else {
        return None;
    };
    if start.close <= 0.0 {
        return None;
    }
    Some((end.close / start.close - 1.0) * 100.0)
}

fn pick_close_on_or_before(series: &[DailyClose], date: &str) -> Option<DailyClose> {
    let mut candidate: Option<DailyClose> = None;
    for point in series {
        if point.date.as_str() <= date {
            candidate = Some(point.clone());
        } else {
            break;
        }
    }
    candidate.or_else(|| series.first().cloned())
}

fn pick_close_on_or_after(series: &[DailyClose], date: &str) -> Option<DailyClose> {
    for point in series {
        if point.date.as_str() >= date {
            return Some(point.clone());
        }
    }
    series.last().cloned()
}

/// Merges two series: deduplicates by date (later series wins) and sorts ascending.
pub fn merge_closes(a: &[DailyClose], b: &[DailyClose]) -> Vec<DailyClose> {
    let mut by_date: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
    for point in a.iter().chain(b) {
        by_date.insert(point.date.clone(), point.close);
    }
    by_date
        .into_iter()
        .map(|(date, close)| DailyClose { date, close })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn response_with(columns: &[&str], data: Vec<serde_json::Value>) -> MoexCandlesResponse {
        MoexCandlesResponse {
            candles: Some(MoexCandles {
                columns: columns.iter().map(|s| (*s).to_owned()).collect(),
                data: data
                    .into_iter()
                    .map(|row| row.as_array().unwrap().clone())
                    .collect(),
            }),
        }
    }

    #[test]
    fn parse_candles_handles_column_order_and_filters() {
        // "close" and "begin" are not first; a non-positive close and a string
        // close must be dropped; the begin timestamp is sliced to its date part.
        let parsed = parse_candles(response_with(
            &["open", "begin", "close", "low"],
            vec![
                json!(["10", "2026-01-10 10:00:00", "100.0", "9"]),
                json!(["10", "2026-01-11 10:00:00", "0.0", "9"]),
                json!(["10", "2026-01-12 10:00:00", "-5.0", "9"]),
                json!(["10", "2026-01-13 10:00:00", "110.0", "9"]),
            ],
        ));
        assert_eq!(
            parsed,
            vec![
                DailyClose {
                    date: "2026-01-10".to_owned(),
                    close: 100.0
                },
                DailyClose {
                    date: "2026-01-13".to_owned(),
                    close: 110.0
                },
            ]
        );
    }

    #[test]
    fn parse_candles_returns_empty_when_columns_missing() {
        let parsed = parse_candles(response_with(&["open", "low"], vec![json!(["10", "9"])]));
        assert!(parsed.is_empty());
        let parsed = parse_candles(MoexCandlesResponse { candles: None });
        assert!(parsed.is_empty());
    }

    #[test]
    fn return_pct_picks_boundaries_on_or_around() {
        let series = vec![
            DailyClose {
                date: "2026-01-01".to_owned(),
                close: 100.0,
            },
            DailyClose {
                date: "2026-01-15".to_owned(),
                close: 110.0,
            },
            DailyClose {
                date: "2026-02-10".to_owned(),
                close: 121.0,
            },
            DailyClose {
                date: "2026-02-20".to_owned(),
                close: 132.0,
            },
        ];
        // from (01-20) falls between 01-15 and 02-10 -> start = 110 (on-or-before);
        // to (02-15) falls between 02-10 and 02-20 -> end = 132 (on-or-after) -> +20%.
        let pct = return_pct_from_closes(&series, "2026-01-20", "2026-02-15").unwrap();
        assert!((pct - 20.0).abs() < 1e-9);
    }

    #[test]
    fn return_pct_falls_back_to_series_edges() {
        let series = vec![
            DailyClose {
                date: "2026-02-01".to_owned(),
                close: 100.0,
            },
            DailyClose {
                date: "2026-02-05".to_owned(),
                close: 105.0,
            },
        ];
        // from is before the whole series -> start = first (100); to is after
        // the whole series -> end = last (105) -> +5%.
        let pct = return_pct_from_closes(&series, "2026-01-01", "2026-03-01").unwrap();
        assert!((pct - 5.0).abs() < 1e-9);
    }

    #[test]
    fn return_pct_returns_null_when_invalid() {
        assert!(return_pct_from_closes(&[], "2026-01-01", "2026-02-01").is_none());
        let non_positive = vec![DailyClose {
            date: "2026-01-01".to_owned(),
            close: 0.0,
        }];
        assert!(return_pct_from_closes(&non_positive, "2026-01-01", "2026-02-01").is_none());
    }

    #[test]
    fn merge_closes_dedupes_and_sorts() {
        let a = vec![
            DailyClose {
                date: "2026-01-02".to_owned(),
                close: 2.0,
            },
            DailyClose {
                date: "2026-01-01".to_owned(),
                close: 1.0,
            },
        ];
        let b = vec![
            DailyClose {
                date: "2026-01-02".to_owned(),
                close: 22.0,
            },
            DailyClose {
                date: "2026-01-03".to_owned(),
                close: 3.0,
            },
        ];
        let merged = merge_closes(&a, &b);
        assert_eq!(
            merged,
            vec![
                DailyClose {
                    date: "2026-01-01".to_owned(),
                    close: 1.0
                },
                DailyClose {
                    date: "2026-01-02".to_owned(),
                    close: 22.0
                },
                DailyClose {
                    date: "2026-01-03".to_owned(),
                    close: 3.0
                },
            ]
        );
    }
}
