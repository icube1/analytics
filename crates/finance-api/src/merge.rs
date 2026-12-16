//! Server-side portfolio merge semantics, ported from the Next application's
//! `lib/merge-portfolio-storage.ts`, `lib/merge-broker-reports.ts` and
//! `app/api/portfolio/route.ts`.
//!
//! The finance-api stores portfolio documents as opaque JSON. When a client
//! PUTs a partial/empty document we must not wipe server-side accounts,
//! custom assets or the tax profile, so PUT applies these merge rules before
//! creating a new revision.

use std::collections::HashSet;

use serde_json::{json, Map, Value};

pub const DEFAULT_PORTFOLIO_ID: &str = "default";

/// Mirrors Next's `sanitizePortfolioId`: replace any non `[A-Za-z0-9_-]` char
/// with `_`, cap at 64 chars, fall back to "default" when empty.
pub fn sanitize_portfolio_id(id: &str) -> String {
    let mut out = String::new();
    for ch in id.chars().take(64) {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        DEFAULT_PORTFOLIO_ID.to_owned()
    } else {
        out
    }
}

fn f64_field(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Read `key` but fall back to `fallback_key` when `key` is absent or null
/// (mirrors JS `a.key ?? a.fallbackKey`).
fn f64_field_or(value: &Value, key: &str, fallback_key: &str) -> f64 {
    value
        .get(key)
        .and_then(Value::as_f64)
        .or_else(|| value.get(fallback_key).and_then(Value::as_f64))
        .unwrap_or(0.0)
}

/// Emit integers without a decimal point, floats otherwise. Non-finite values
/// collapse to 0 to keep serde_json from panicking.
fn num(f: f64) -> Value {
    if !f.is_finite() {
        return Value::from(0);
    }
    if f.fract() == 0.0 && f >= -(1i64 << 53) as f64 && f <= (1i64 << 53) as f64 {
        Value::from(f as i64)
    } else {
        Value::from(f)
    }
}

fn account_key(account: &Value) -> String {
    account
        .get("contract")
        .and_then(Value::as_str)
        .or_else(|| {
            account
                .get("report")
                .and_then(|r| r.get("contract"))
                .and_then(Value::as_str)
        })
        .or_else(|| account.get("id").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

fn custom_asset_count(assets: &Value) -> usize {
    let items = assets
        .get("items")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let debts = assets
        .get("otherDebts")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    items + debts
}

/// Next's `pickCustomAssets`: an empty incoming set is only accepted when the
/// stored set is empty too, so a fresh browser does not wipe saved assets.
pub fn pick_custom_assets(incoming: Option<&Value>, stored: Option<&Value>) -> Value {
    match (incoming, stored) {
        (Some(incoming), Some(stored)) => {
            if custom_asset_count(incoming) == 0 && custom_asset_count(stored) > 0 {
                stored.clone()
            } else {
                incoming.clone()
            }
        }
        (Some(incoming), None) => incoming.clone(),
        (None, Some(stored)) => stored.clone(),
        (None, None) => json!({ "items": [], "otherDebts": [] }),
    }
}

fn upsert_account(entries: &mut Vec<(String, Value)>, account: &Value, removed: &HashSet<String>) {
    if account.is_null() {
        return;
    }
    let key = account_key(account);
    let id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if removed.contains(&key) || (!id.is_empty() && removed.contains(&id)) {
        return;
    }
    if let Some(slot) = entries.iter_mut().find(|(k, _)| *k == key) {
        slot.1 = account.clone();
    } else {
        entries.push((key, account.clone()));
    }
}

/// Next's `mergeAccounts`: accounts are merged by key (contract/report.contract/id),
/// stored first, incoming overwriting; explicit removal only via `removedAccountIds`.
pub fn merge_accounts(
    stored: Option<&Value>,
    incoming: Option<&Value>,
    removed_ids: &[String],
) -> Value {
    let removed: HashSet<String> = removed_ids
        .iter()
        .map(|s| s.trim().to_lowercase())
        .collect();

    let mut entries: Vec<(String, Value)> = Vec::new();
    for account in stored.and_then(Value::as_array).into_iter().flatten() {
        upsert_account(&mut entries, account, &removed);
    }
    for account in incoming.and_then(Value::as_array).into_iter().flatten() {
        upsert_account(&mut entries, account, &removed);
    }
    Value::Array(entries.into_iter().map(|(_, v)| v).collect())
}

/// Merge a client-supplied document into the stored document, mirroring the
/// PUT handler in `app/api/portfolio/route.ts`. `existing` may be `None` when
/// no revision has been stored yet. The caller sets the final `id` from the
/// query string afterwards.
pub fn merge_portfolio_document(existing: Option<&Value>, incoming: &Value) -> Value {
    let existing_obj = existing.and_then(Value::as_object);
    let incoming_obj = incoming.as_object();

    // Start from the full existing document (Next spreads `...current`).
    let mut merged: Map<String, Value> = existing_obj.cloned().unwrap_or_default();

    // title / groupId / compoundParams / lastBrokerFileName: incoming wins
    // unless null/absent (Next uses `??`).
    for field in ["title", "groupId", "compoundParams", "lastBrokerFileName"] {
        match incoming_obj.and_then(|o| o.get(field)) {
            Some(v) if !v.is_null() => {
                merged.insert(field.to_owned(), v.clone());
            }
            _ => {
                if let Some(ev) = existing_obj.and_then(|o| o.get(field)) {
                    merged.insert(field.to_owned(), ev.clone());
                }
            }
        }
    }

    // taxProfile: `body.taxProfile ? { ...current.taxProfile, ...body.taxProfile }
    //            : current.taxProfile` (shallow merge).
    match (
        incoming_obj.and_then(|o| o.get("taxProfile")),
        existing_obj.and_then(|o| o.get("taxProfile")),
    ) {
        (Some(inc), _) => {
            let mut tp = existing_obj
                .and_then(|o| o.get("taxProfile"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if let Some(inc_obj) = inc.as_object() {
                for (k, v) in inc_obj {
                    tp.insert(k.clone(), v.clone());
                }
            }
            merged.insert("taxProfile".to_owned(), Value::Object(tp));
        }
        (None, Some(ev)) => {
            merged.insert("taxProfile".to_owned(), ev.clone());
        }
        (None, None) => {}
    }

    // brokerReport: `body.brokerReport !== undefined ? body.brokerReport : current.brokerReport`.
    if let Some(v) = incoming_obj.and_then(|o| o.get("brokerReport")) {
        merged.insert("brokerReport".to_owned(), v.clone());
    } else if let Some(ev) = existing_obj.and_then(|o| o.get("brokerReport")) {
        merged.insert("brokerReport".to_owned(), ev.clone());
    }

    // brokerAccounts: union by key minus removedAccountIds.
    let removed_ids: Vec<String> = incoming_obj
        .and_then(|o| o.get("removedAccountIds"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    merged.insert(
        "brokerAccounts".to_owned(),
        merge_accounts(
            existing_obj.and_then(|o| o.get("brokerAccounts")),
            incoming_obj.and_then(|o| o.get("brokerAccounts")),
            &removed_ids,
        ),
    );

    // customAssets: pickCustomAssets.
    merged.insert(
        "customAssets".to_owned(),
        pick_custom_assets(
            incoming_obj.and_then(|o| o.get("customAssets")),
            existing_obj.and_then(|o| o.get("customAssets")),
        ),
    );

    // brokerSnapshots / debtBalanceHistory / forecastPlans: incoming wins when
    // present, else keep existing, else default to [].
    for field in ["brokerSnapshots", "debtBalanceHistory", "forecastPlans"] {
        match incoming_obj.and_then(|o| o.get(field)) {
            Some(v) => {
                merged.insert(field.to_owned(), v.clone());
            }
            None => {
                if let Some(ev) = existing_obj.and_then(|o| o.get(field)) {
                    merged.insert(field.to_owned(), ev.clone());
                } else {
                    merged.insert(field.to_owned(), Value::Array(vec![]));
                }
            }
        }
    }

    merged.insert("version".to_owned(), Value::from(1));
    merged.insert(
        "updatedAt".to_owned(),
        Value::String(chrono::Utc::now().to_rfc3339()),
    );

    Value::Object(merged)
}

// ---------------------------------------------------------------------------
// Broker report combination (for the /summary endpoint).
// ---------------------------------------------------------------------------

fn ru_date_key(value: &str) -> Option<(i32, u32, u32)> {
    let mut parts = value.trim().split('.');
    let d: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let y: i32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((y, m, d))
}

fn pick_earlier_date(left: &str, right: &str) -> String {
    match (ru_date_key(left), ru_date_key(right)) {
        (None, _) => {
            if right.is_empty() {
                left.to_owned()
            } else {
                right.to_owned()
            }
        }
        (_, None) => {
            if left.is_empty() {
                right.to_owned()
            } else {
                left.to_owned()
            }
        }
        (Some(l), Some(r)) => {
            if l <= r {
                left.to_owned()
            } else {
                right.to_owned()
            }
        }
    }
}

fn pick_later_date(left: &str, right: &str) -> String {
    match (ru_date_key(left), ru_date_key(right)) {
        (None, _) => {
            if right.is_empty() {
                left.to_owned()
            } else {
                right.to_owned()
            }
        }
        (_, None) => {
            if left.is_empty() {
                right.to_owned()
            } else {
                left.to_owned()
            }
        }
        (Some(l), Some(r)) => {
            if l >= r {
                left.to_owned()
            } else {
                right.to_owned()
            }
        }
    }
}

fn unique_joined(values: &[&str]) -> String {
    let mut seen = HashSet::new();
    let mut ordered: Vec<String> = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            ordered.push(trimmed.to_owned());
        }
    }
    ordered.join(" + ")
}

fn merge_security_positions(positions: &[Value]) -> Vec<Value> {
    let mut by_isin: Vec<(String, Value)> = Vec::new();
    for pos in positions {
        let isin = pos
            .get("isin")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let key = isin.clone();
        match by_isin.iter_mut().find(|(k, _)| *k == key) {
            Some((_, existing)) => {
                let quantity_start =
                    f64_field(existing, "quantityStart") + f64_field(pos, "quantityStart");
                let quantity_end =
                    f64_field(existing, "quantityEnd") + f64_field(pos, "quantityEnd");
                let value_start = f64_field(existing, "valueStart") + f64_field(pos, "valueStart");
                let value_end = f64_field(existing, "valueEnd") + f64_field(pos, "valueEnd");
                let quantity_planned = f64_field_or(existing, "quantityPlanned", "quantityEnd")
                    + f64_field_or(pos, "quantityPlanned", "quantityEnd");
                let planned_credits =
                    f64_field(existing, "plannedCredits") + f64_field(pos, "plannedCredits");
                let planned_debits =
                    f64_field(existing, "plannedDebits") + f64_field(pos, "plannedDebits");
                let value_change =
                    f64_field(existing, "valueChange") + f64_field(pos, "valueChange");
                let price_start = if quantity_start > 0.0 {
                    value_start / quantity_start
                } else if f64_field(existing, "priceStart") != 0.0 {
                    f64_field(existing, "priceStart")
                } else {
                    f64_field(pos, "priceStart")
                };
                let price_end = if quantity_end > 0.0 {
                    value_end / quantity_end
                } else if f64_field(existing, "priceEnd") != 0.0 {
                    f64_field(existing, "priceEnd")
                } else {
                    f64_field(pos, "priceEnd")
                };
                let obj = existing.as_object_mut().unwrap();
                obj.insert("quantityStart".to_owned(), num(quantity_start));
                obj.insert("quantityEnd".to_owned(), num(quantity_end));
                obj.insert("quantityPlanned".to_owned(), num(quantity_planned));
                obj.insert("plannedCredits".to_owned(), num(planned_credits));
                obj.insert("plannedDebits".to_owned(), num(planned_debits));
                obj.insert("valueStart".to_owned(), num(value_start));
                obj.insert("valueEnd".to_owned(), num(value_end));
                obj.insert("valueChange".to_owned(), num(value_change));
                obj.insert("priceStart".to_owned(), num(price_start));
                obj.insert("priceEnd".to_owned(), num(price_end));
            }
            None => {
                let mut item = pos.clone();
                if let Some(o) = item.as_object_mut() {
                    let id = if isin.is_empty() {
                        pos.get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned()
                    } else {
                        isin.clone()
                    };
                    o.insert("id".to_owned(), Value::String(id));
                }
                by_isin.push((key, item));
            }
        }
    }
    by_isin.into_iter().map(|(_, v)| v).collect()
}

fn merge_cash_positions(items: &[Value]) -> Vec<Value> {
    let mut by_currency: Vec<(String, Value)> = Vec::new();
    for item in items {
        let currency = item
            .get("currency")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let key = currency.clone();
        match by_currency.iter_mut().find(|(k, _)| *k == key) {
            Some((_, existing)) => {
                let start = f64_field(existing, "start") + f64_field(item, "start");
                let end = f64_field(existing, "end") + f64_field(item, "end");
                let end_planned = f64_field_or(existing, "endPlanned", "end")
                    + f64_field_or(item, "endPlanned", "end");
                let change = f64_field(existing, "change") + f64_field(item, "change");
                let planned_credits =
                    f64_field(existing, "plannedCredits") + f64_field(item, "plannedCredits");
                let planned_debits =
                    f64_field(existing, "plannedDebits") + f64_field(item, "plannedDebits");
                let existing_platform = existing
                    .get("platform")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let item_platform = item.get("platform").and_then(Value::as_str).unwrap_or("");
                let platform = if existing_platform == item_platform {
                    existing_platform.to_owned()
                } else {
                    let joined = unique_joined(&[existing_platform, item_platform]);
                    if joined.is_empty() {
                        existing_platform.to_owned()
                    } else {
                        joined
                    }
                };
                let rate_end = if f64_field(existing, "rateEnd") != 0.0 {
                    f64_field(existing, "rateEnd")
                } else {
                    f64_field(item, "rateEnd")
                };
                let obj = existing.as_object_mut().unwrap();
                obj.insert("platform".to_owned(), Value::String(platform));
                obj.insert("rateEnd".to_owned(), num(rate_end));
                obj.insert("start".to_owned(), num(start));
                obj.insert("change".to_owned(), num(change));
                obj.insert("end".to_owned(), num(end));
                obj.insert("plannedCredits".to_owned(), num(planned_credits));
                obj.insert("plannedDebits".to_owned(), num(planned_debits));
                obj.insert("endPlanned".to_owned(), num(end_planned));
            }
            None => by_currency.push((key, item.clone())),
        }
    }
    by_currency.into_iter().map(|(_, v)| v).collect()
}

fn str_of<'a>(report: &'a Value, key: &str) -> &'a str {
    report.get(key).and_then(Value::as_str).unwrap_or("")
}

fn prefix_id(item: &Value, prefix: &str, index: usize) -> Value {
    let mut v = item.clone();
    if let Some(o) = v.as_object_mut() {
        let inner = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| index.to_string());
        o.insert("id".to_owned(), Value::String(format!("{prefix}:{inner}")));
    }
    v
}

fn merge_account_kind(reports: &[&Value]) -> Option<Value> {
    let mut kinds: Vec<String> = Vec::new();
    for report in reports {
        if let Some(k) = report.get("accountKind").and_then(Value::as_str) {
            if !k.is_empty() && !kinds.iter().any(|existing| existing == k) {
                kinds.push(k.to_owned());
            }
        }
    }
    if kinds.len() == 1 {
        Some(Value::String(kinds.into_iter().next().unwrap()))
    } else {
        None
    }
}

fn merge_tax_summaries(reports: &[&Value]) -> Option<Value> {
    let with_tax: Vec<&Value> = reports
        .iter()
        .copied()
        .filter(|r| r.get("tax").is_some_and(|t| !t.is_null()))
        .collect();
    if with_tax.is_empty() {
        return None;
    }
    if with_tax.len() == 1 {
        return with_tax[0].get("tax").cloned();
    }

    let mut rows: Vec<Value> = Vec::new();
    let mut income = 0.0;
    let mut expense = 0.0;
    let mut loss_carry = 0.0;
    let mut tax_due = 0.0;
    let mut bands: Vec<(f64, f64, f64)> = Vec::new();
    let mut year = String::new();

    for (index, report) in with_tax.iter().enumerate() {
        let tax = report.get("tax").unwrap();
        if index == 0 {
            year = tax
                .get("year")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
        }
        if let Some(arr) = tax.get("rows").and_then(Value::as_array) {
            rows.extend(arr.iter().cloned());
        }
        income += f64_field(tax, "income");
        expense += f64_field(tax, "expense");
        loss_carry += f64_field(tax, "lossCarry").abs();
        tax_due += f64_field(tax, "taxDue");
        if let Some(arr) = tax.get("rateBands").and_then(Value::as_array) {
            for band in arr {
                let rate = f64_field(band, "rate");
                let base = f64_field(band, "base");
                let tax_value = f64_field(band, "tax");
                if let Some(slot) = bands
                    .iter_mut()
                    .find(|(r, _, _)| (*r - rate).abs() < f64::EPSILON)
                {
                    slot.1 += base;
                    slot.2 += tax_value;
                } else {
                    bands.push((rate, base, tax_value));
                }
            }
        }
    }
    bands.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let rate_bands: Vec<Value> = bands
        .into_iter()
        .map(|(rate, base, tax)| json!({ "rate": num(rate), "base": num(base), "tax": num(tax) }))
        .collect();

    Some(json!({
        "year": year,
        "rows": rows,
        "income": num(income),
        "expense": num(expense),
        "realized": num(income - expense),
        "rateBands": rate_bands,
        "taxDue": num(tax_due),
        "lossCarry": num(loss_carry),
    }))
}

/// Next's `combineBrokerReports`: 0 reports → null, 1 → that report, many →
/// merged aggregate across accounts.
pub fn combine_broker_reports(reports: &[Value]) -> Value {
    let present: Vec<&Value> = reports.iter().filter(|r| !r.is_null()).collect();
    if present.is_empty() {
        return Value::Null;
    }
    if present.len() == 1 {
        return present[0].clone();
    }

    let collect = |key: &str| -> Vec<Value> {
        present
            .iter()
            .flat_map(|r| {
                r.get(key)
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
                    .iter()
                    .cloned()
            })
            .collect()
    };

    let securities = merge_security_positions(&collect("securities"));
    let cash = merge_cash_positions(&collect("cash"));

    let mut trades: Vec<Value> = Vec::new();
    let mut cash_flows: Vec<Value> = Vec::new();
    for (index, report) in present.iter().enumerate() {
        let prefix = report
            .get("contract")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("account-{index}"));
        if let Some(arr) = report.get("trades").and_then(Value::as_array) {
            for (i, trade) in arr.iter().enumerate() {
                trades.push(prefix_id(trade, &prefix, i));
            }
        }
        if let Some(arr) = report.get("cashFlows").and_then(Value::as_array) {
            for (i, flow) in arr.iter().enumerate() {
                cash_flows.push(prefix_id(flow, &prefix, i));
            }
        }
    }

    let sum = |key: &str| -> f64 { present.iter().map(|r| f64_field(r, key)).sum() };

    let assets_start = sum("assetsStart");
    let assets_end = sum("assetsEnd");
    let securities_start = sum("securitiesStart");
    let securities_end = sum("securitiesEnd");
    let cash_start = sum("cashStart");
    let cash_end = sum("cashEnd");

    let mut period_start = str_of(present[0], "periodStart").to_owned();
    let mut period_end = str_of(present[0], "periodEnd").to_owned();
    let mut created_at = str_of(present[0], "createdAt").to_owned();
    for report in &present[1..] {
        period_start = pick_earlier_date(&period_start, str_of(report, "periodStart"));
        period_end = pick_later_date(&period_end, str_of(report, "periodEnd"));
        created_at = pick_later_date(&created_at, str_of(report, "createdAt"));
    }

    let investor = unique_joined(
        &present
            .iter()
            .filter_map(|r| r.get("investor").and_then(Value::as_str))
            .collect::<Vec<_>>(),
    );
    let contract = unique_joined(
        &present
            .iter()
            .filter_map(|r| r.get("contract").and_then(Value::as_str))
            .collect::<Vec<_>>(),
    );
    let deposits = collect("deposits");

    let mut obj = Map::new();
    obj.insert("periodStart".to_owned(), Value::String(period_start));
    obj.insert("periodEnd".to_owned(), Value::String(period_end));
    obj.insert("createdAt".to_owned(), Value::String(created_at));
    obj.insert("investor".to_owned(), Value::String(investor));
    obj.insert("contract".to_owned(), Value::String(contract));
    obj.insert("assetsStart".to_owned(), num(assets_start));
    obj.insert("assetsEnd".to_owned(), num(assets_end));
    obj.insert("assetsChange".to_owned(), num(assets_end - assets_start));
    obj.insert("securitiesStart".to_owned(), num(securities_start));
    obj.insert("securitiesEnd".to_owned(), num(securities_end));
    obj.insert("cashStart".to_owned(), num(cash_start));
    obj.insert("cashEnd".to_owned(), num(cash_end));
    obj.insert("securities".to_owned(), Value::Array(securities));
    obj.insert("cash".to_owned(), Value::Array(cash));
    obj.insert("trades".to_owned(), Value::Array(trades));
    obj.insert("cashFlows".to_owned(), Value::Array(cash_flows));
    if let Some(kind) = merge_account_kind(&present) {
        obj.insert("accountKind".to_owned(), kind);
    }
    obj.insert("deposits".to_owned(), Value::Array(deposits));
    if let Some(tax) = merge_tax_summaries(&present) {
        obj.insert("tax".to_owned(), tax);
    }

    Value::Object(obj)
}

/// Build the combined summary document returned by `/portfolio/summary`,
/// mirroring `app/api/portfolio/summary/route.ts`.
pub fn build_summary_document(portfolios: &[Value], group_id: Option<&str>) -> Value {
    let collect_from_docs = |key: &str| -> Vec<Value> {
        portfolios
            .iter()
            .flat_map(|doc| {
                doc.get(key)
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
                    .iter()
                    .cloned()
            })
            .collect()
    };

    let broker_accounts = collect_from_docs("brokerAccounts");
    let broker_snapshots = collect_from_docs("brokerSnapshots");
    let debt_balance_history = collect_from_docs("debtBalanceHistory");
    let custom_items: Vec<Value> = portfolios
        .iter()
        .flat_map(|doc| {
            doc.get("customAssets")
                .and_then(|a| a.get("items"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .cloned()
        })
        .collect();
    let custom_debts: Vec<Value> = portfolios
        .iter()
        .flat_map(|doc| {
            doc.get("customAssets")
                .and_then(|a| a.get("otherDebts"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .cloned()
        })
        .collect();

    let tax_profile = portfolios
        .iter()
        .find_map(|doc| {
            let tp = doc.get("taxProfile")?;
            if f64_field(tp, "annualIncome") > 0.0
                || tp.get("taxYear").is_some_and(Value::is_number)
            {
                Some(tp.clone())
            } else {
                None
            }
        })
        .or_else(|| {
            portfolios
                .first()
                .and_then(|doc| doc.get("taxProfile"))
                .cloned()
        });

    let report_inputs: Vec<Value> = broker_accounts
        .iter()
        .filter_map(|account| account.get("report").cloned())
        .collect();
    let broker_report = combine_broker_reports(&report_inputs);

    let compound_params = portfolios
        .first()
        .and_then(|doc| doc.get("compoundParams"))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    let last_broker_file_name = portfolios
        .iter()
        .filter_map(|doc| doc.get("lastBrokerFileName").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");

    let title = match group_id {
        Some(gid) => format!("Сводный: {gid}"),
        None => "Сводный по всем портфелям".to_owned(),
    };

    let mut obj = Map::new();
    obj.insert("id".to_owned(), Value::String("summary".to_owned()));
    obj.insert("title".to_owned(), Value::String(title));
    obj.insert(
        "groupId".to_owned(),
        Value::String(group_id.unwrap_or("all").to_owned()),
    );
    if let Some(tp) = tax_profile {
        obj.insert("taxProfile".to_owned(), tp);
    }
    obj.insert("version".to_owned(), Value::from(1));
    obj.insert(
        "updatedAt".to_owned(),
        Value::String(chrono::Utc::now().to_rfc3339()),
    );
    obj.insert("brokerReport".to_owned(), broker_report);
    obj.insert("brokerAccounts".to_owned(), Value::Array(broker_accounts));
    obj.insert("brokerSnapshots".to_owned(), Value::Array(broker_snapshots));
    obj.insert(
        "debtBalanceHistory".to_owned(),
        Value::Array(debt_balance_history),
    );
    obj.insert("forecastPlans".to_owned(), Value::Array(vec![]));
    obj.insert("compoundParams".to_owned(), compound_params);
    obj.insert(
        "customAssets".to_owned(),
        json!({ "items": custom_items, "otherDebts": custom_debts }),
    );
    obj.insert(
        "lastBrokerFileName".to_owned(),
        Value::String(last_broker_file_name),
    );

    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_portfolio_ids() {
        assert_eq!(sanitize_portfolio_id(""), DEFAULT_PORTFOLIO_ID);
        assert_eq!(sanitize_portfolio_id("default"), "default");
        assert_eq!(sanitize_portfolio_id("My Portfolio!"), "My_Portfolio_");
        assert_eq!(sanitize_portfolio_id("../evil"), "___evil");
    }

    #[test]
    fn pick_custom_assets_keeps_stored_when_incoming_empty() {
        let stored = json!({ "items": [{ "id": "a" }], "otherDebts": [] });
        let incoming = json!({ "items": [], "otherDebts": [] });
        let picked = pick_custom_assets(Some(&incoming), Some(&stored));
        assert_eq!(picked["items"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn pick_custom_assets_incoming_wins_when_filled() {
        let stored = json!({ "items": [{ "id": "a" }], "otherDebts": [] });
        let incoming = json!({ "items": [{ "id": "b" }], "otherDebts": [] });
        let picked = pick_custom_assets(Some(&incoming), Some(&stored));
        assert_eq!(picked["items"][0]["id"], "b");
    }

    #[test]
    fn merge_accounts_unions_and_removes() {
        let stored = json!([
            { "id": "acct", "contract": "ABC" },
            { "id": "gone", "contract": "REMOVE" }
        ]);
        let incoming = json!([{ "id": "acct2", "contract": "DEF" }]);
        let merged = merge_accounts(Some(&stored), Some(&incoming), &["remove".to_owned()]);
        let arr = merged.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        let contracts: Vec<&str> = arr
            .iter()
            .map(|a| a["contract"].as_str().unwrap())
            .collect();
        assert!(contracts.contains(&"ABC"));
        assert!(contracts.contains(&"DEF"));
        assert!(!contracts.contains(&"REMOVE"));
    }

    #[test]
    fn merge_accounts_incoming_overwrites_same_key() {
        let stored = json!([{ "id": "old", "contract": "ABC", "label": "old" }]);
        let incoming = json!([{ "id": "new", "contract": "abc", "label": "new" }]);
        let merged = merge_accounts(Some(&stored), Some(&incoming), &[]);
        let arr = merged.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["label"], "new");
    }

    #[test]
    fn merge_document_preserves_server_data_when_client_empty() {
        let existing = json!({
            "id": "default",
            "version": 1,
            "title": "Основной",
            "taxProfile": { "annualIncome": 3_000_000, "taxYear": 2027 },
            "brokerAccounts": [{ "id": "acct", "contract": "ABC" }],
            "customAssets": { "items": [{ "id": "x" }], "otherDebts": [] },
            "compoundParams": { "initialCapital": 100_000 },
            "brokerSnapshots": [{ "id": "snap" }]
        });
        let incoming = json!({
            "version": 1,
            "brokerAccounts": [],
            "customAssets": { "items": [], "otherDebts": [] },
            "removedAccountIds": []
        });
        let merged = merge_portfolio_document(Some(&existing), &incoming);
        assert_eq!(merged["taxProfile"]["annualIncome"], 3_000_000);
        assert_eq!(merged["brokerAccounts"].as_array().unwrap().len(), 1);
        assert_eq!(merged["customAssets"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(merged["brokerSnapshots"].as_array().unwrap().len(), 1);
        assert_eq!(merged["compoundParams"]["initialCapital"], 100_000);
        assert!(merged.get("removedAccountIds").is_none());
    }

    #[test]
    fn merge_document_applies_removed_account_ids() {
        let existing = json!({
            "id": "default",
            "version": 1,
            "brokerAccounts": [
                { "id": "keep", "contract": "KEEP" },
                { "id": "drop", "contract": "DROP" }
            ]
        });
        let incoming = json!({ "version": 1, "removedAccountIds": ["drop"] });
        let merged = merge_portfolio_document(Some(&existing), &incoming);
        let arr = merged["brokerAccounts"].as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["contract"], "KEEP");
    }

    #[test]
    fn merge_document_merges_tax_profile_shallow() {
        let existing = json!({ "id": "default", "taxProfile": { "annualIncome": 3_000_000, "paidNdfl": 100 } });
        let incoming = json!({ "version": 1, "taxProfile": { "annualIncome": 5_000_000 } });
        let merged = merge_portfolio_document(Some(&existing), &incoming);
        assert_eq!(merged["taxProfile"]["annualIncome"], 5_000_000);
        assert_eq!(merged["taxProfile"]["paidNdfl"], 100);
    }

    #[test]
    fn combine_broker_reports_sums_accounts() {
        let report_a = json!({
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
        });
        let report_b = json!({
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
        });
        let combined = combine_broker_reports(&[report_a, report_b]);
        assert_eq!(combined["assetsStart"], 150);
        assert_eq!(combined["assetsEnd"], 260);
        assert_eq!(combined["periodStart"], "01.01.2026");
        assert_eq!(combined["periodEnd"], "28.02.2026");
        assert_eq!(combined["securities"].as_array().unwrap().len(), 1);
        assert_eq!(combined["securities"][0]["quantityStart"], 15);
        assert_eq!(combined["cash"].as_array().unwrap().len(), 1);
        assert_eq!(combined["cash"][0]["end"], 30);
        assert_eq!(combined["trades"].as_array().unwrap().len(), 2);
        assert_eq!(combined["contract"], "A + B");
    }

    #[test]
    fn combine_single_report_is_passthrough() {
        let report = json!({ "contract": "A", "assetsStart": 100 });
        let combined = combine_broker_reports(&[report.clone()]);
        assert_eq!(combined, report);
    }

    #[test]
    fn combine_no_reports_is_null() {
        assert_eq!(combine_broker_reports(&[]), Value::Null);
    }
}
