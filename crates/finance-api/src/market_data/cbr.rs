//! CBR daily FX rates client + normalization. Port of `lib/market-data/cbr-client.ts`.

use std::collections::HashMap;

use chrono::{Days, NaiveDate};
use serde::Deserialize;

use crate::market_data::json_number;

#[derive(Clone, Debug, PartialEq)]
pub struct CbrDailyRates {
    pub date: String,
    pub rates: HashMap<String, f64>,
}

#[derive(Debug, Deserialize)]
pub struct CbrJson {
    #[serde(default, rename = "Date")]
    pub date: Option<String>,
    #[serde(default, rename = "Valute")]
    pub valute: Option<HashMap<String, CbrValute>>,
}

#[derive(Debug, Deserialize)]
pub struct CbrValute {
    #[serde(rename = "CharCode")]
    pub char_code: String,
    #[serde(default, rename = "Value")]
    pub value: serde_json::Value,
    #[serde(default, rename = "Nominal")]
    pub nominal: serde_json::Value,
}

/// Fetches CBR rates for a date, walking up to 7 days back (like the Next
/// client) to tolerate holidays/weekends. Returns `None` when all probes fail.
pub async fn fetch_rates_on_date(
    client: &reqwest::Client,
    base: &str,
    date_iso: &str,
) -> Option<CbrDailyRates> {
    let requested = NaiveDate::parse_from_str(date_iso, "%Y-%m-%d").ok()?;

    for offset in 0..7_u64 {
        let probe = requested.checked_sub_days(Days::new(offset))?;
        let url = format!("{base}/archive/{}/daily_json.js", probe.format("%Y/%m/%d"));
        let parsed = match fetch_once(client, &url).await {
            Ok(parsed) => parsed,
            Err(()) => continue,
        };

        let (date, rates) = parse_rates(parsed);
        let date = if date.is_empty() {
            probe.format("%Y-%m-%d").to_string()
        } else {
            date
        };
        return Some(CbrDailyRates { date, rates });
    }

    None
}

async fn fetch_once(client: &reqwest::Client, url: &str) -> Result<CbrJson, ()> {
    let response = client.get(url).send().await.map_err(|_| ())?;
    if !response.status().is_success() {
        return Err(());
    }
    response.json::<CbrJson>().await.map_err(|_| ())
}

/// Builds `CharCode -> Value/Nominal` from a raw CBR response. The date is
/// sliced to its `YYYY-MM-DD` prefix (empty when absent).
pub fn parse_rates(json: CbrJson) -> (String, HashMap<String, f64>) {
    let date = json
        .date
        .as_deref()
        .map(|d| d.chars().take(10).collect::<String>())
        .unwrap_or_default();

    let mut rates = HashMap::new();
    for item in json.valute.unwrap_or_default().into_values() {
        let nominal = json_number(&item.nominal).unwrap_or(1.0);
        if nominal <= 0.0 {
            continue;
        }
        if let Some(value) = json_number(&item.value) {
            rates.insert(item.char_code.clone(), value / nominal);
        }
    }

    (date, rates)
}

/// Percent change between two rates, or `None` when either side is missing or
/// the start rate is non-positive.
pub fn fx_return_pct(start_rate: Option<f64>, end_rate: Option<f64>) -> Option<f64> {
    let start = start_rate?;
    let end = end_rate?;
    if start <= 0.0 {
        return None;
    }
    Some((end / start - 1.0) * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cbr_json(valute: serde_json::Value) -> CbrJson {
        serde_json::from_value(json!({
            "Date": "2026-01-15T11:30:00+03:00",
            "Valute": valute,
        }))
        .unwrap()
    }

    #[test]
    fn parse_rates_extracts_codes_and_divides_by_nominal() {
        let (date, rates) = parse_rates(cbr_json(json!({
            "USD": { "CharCode": "USD", "Value": 91.1234, "Nominal": 1 },
            "EUR": { "CharCode": "EUR", "Value": 200.0, "Nominal": 2 },
            "CNY": { "CharCode": "CNY", "Value": "12,5", "Nominal": 1 }
        })));
        assert_eq!(date, "2026-01-15");
        assert!((rates["USD"] - 91.1234).abs() < 1e-9);
        assert!((rates["EUR"] - 100.0).abs() < 1e-9);
        assert!((rates["CNY"] - 12.5).abs() < 1e-9);
    }

    #[test]
    fn parse_rates_skips_non_numeric_and_non_positive_nominal() {
        let (_, rates) = parse_rates(cbr_json(json!({
            "A": { "CharCode": "AAA", "Value": "n/a", "Nominal": 1 },
            "B": { "CharCode": "BBB", "Value": 10.0, "Nominal": 0 },
            "C": { "CharCode": "CCC", "Value": 10.0, "Nominal": 2 }
        })));
        assert!(!rates.contains_key("AAA"));
        assert!(!rates.contains_key("BBB"));
        assert!((rates["CCC"] - 5.0).abs() < 1e-9);
    }

    #[test]
    fn parse_rates_handles_missing_valute_and_date() {
        let json = CbrJson {
            date: None,
            valute: None,
        };
        assert_eq!(parse_rates(json), (String::new(), HashMap::new()));
    }

    #[test]
    fn fx_return_pct_cases() {
        assert_eq!(fx_return_pct(None, Some(1.0)), None);
        assert_eq!(fx_return_pct(Some(0.0), Some(1.0)), None);
        assert_eq!(fx_return_pct(Some(-1.0), Some(1.0)), None);
        let up = fx_return_pct(Some(90.0), Some(99.0)).unwrap();
        assert!((up - 10.0).abs() < 1e-9);
        let down = fx_return_pct(Some(100.0), Some(95.0)).unwrap();
        assert!((down + 5.0).abs() < 1e-9);
    }
}
