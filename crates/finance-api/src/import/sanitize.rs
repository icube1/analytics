use serde_json::Value;

pub const BACKUP_FORMAT_VERSION: i64 = 1;
pub const FULL_BACKUP_FORMAT_VERSION: i64 = 2;

#[derive(Clone, Debug)]
pub struct ValidatedBackupV1 {
    pub exported_at: String,
    pub portfolio: Value,
    pub statements: Vec<BackupStatementEntry>,
}

#[derive(Clone, Debug)]
pub struct ValidatedBackupV2 {
    pub exported_at: String,
    pub active_portfolio_id: Option<String>,
    pub portfolios: Vec<Value>,
    pub statements: Vec<BackupStatementEntry>,
}

#[derive(Clone, Debug)]
pub enum ValidatedBackup {
    V1(ValidatedBackupV1),
    V2(ValidatedBackupV2),
}

#[derive(Clone, Debug)]
pub struct BackupStatementEntry {
    pub file_name: String,
    pub content: String,
}

impl ValidatedBackup {
    pub fn format_version(&self) -> i64 {
        match self {
            Self::V1(_) => BACKUP_FORMAT_VERSION,
            Self::V2(_) => FULL_BACKUP_FORMAT_VERSION,
        }
    }

    pub fn exported_at(&self) -> &str {
        match self {
            Self::V1(v) => &v.exported_at,
            Self::V2(v) => &v.exported_at,
        }
    }

    pub fn statements(&self) -> &[BackupStatementEntry] {
        match self {
            Self::V1(v) => &v.statements,
            Self::V2(v) => &v.statements,
        }
    }

    /// All portfolio documents in the backup. For v1 this is the single
    /// legacy document; for v2 it is the full `portfolios` array.
    pub fn portfolios(&self) -> Vec<&Value> {
        match self {
            Self::V1(v) => vec![&v.portfolio],
            Self::V2(v) => v.portfolios.iter().collect(),
        }
    }

    /// Единственный документ портфеля для однодокументной модели хранилища.
    /// Для v2 берётся активный портфель (по activePortfolioId) либо первый.
    pub fn primary_portfolio(&self) -> &Value {
        match self {
            Self::V1(v) => &v.portfolio,
            Self::V2(v) => {
                if let Some(id) = v.active_portfolio_id.as_deref() {
                    if let Some(doc) = v
                        .portfolios
                        .iter()
                        .find(|d| d.get("id").and_then(Value::as_str) == Some(id))
                    {
                        return doc;
                    }
                }
                &v.portfolios[0]
            }
        }
    }
}

/// Принимает и v1, и v2: маршрут /backup/import и /backup диспетчеризуют по formatVersion.
pub fn validate_backup(value: &Value) -> Result<ValidatedBackup, String> {
    let format_version = value
        .get("formatVersion")
        .and_then(Value::as_i64)
        .ok_or_else(|| "missing formatVersion".to_owned())?;
    match format_version {
        BACKUP_FORMAT_VERSION => Ok(ValidatedBackup::V1(validate_backup_v1(value)?)),
        FULL_BACKUP_FORMAT_VERSION => Ok(ValidatedBackup::V2(validate_backup_v2(value)?)),
        other => Err(format!("unsupported formatVersion {other}")),
    }
}

pub fn validate_backup_v1(value: &Value) -> Result<ValidatedBackupV1, String> {
    let format_version = value
        .get("formatVersion")
        .and_then(Value::as_i64)
        .ok_or_else(|| "missing formatVersion".to_owned())?;
    if format_version != BACKUP_FORMAT_VERSION {
        return Err(format!("unsupported formatVersion {format_version}"));
    }

    let exported_at = value
        .get("exportedAt")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing exportedAt".to_owned())?
        .to_owned();

    let portfolio = value
        .get("portfolio")
        .cloned()
        .ok_or_else(|| "missing portfolio".to_owned())?;
    sanitize_portfolio_document(&portfolio)?;

    let statements = parse_statements(value.get("statements"))?;

    Ok(ValidatedBackupV1 {
        exported_at,
        portfolio: sanitize_portfolio_document(&portfolio)?,
        statements,
    })
}

pub fn validate_backup_v2(value: &Value) -> Result<ValidatedBackupV2, String> {
    let format_version = value
        .get("formatVersion")
        .and_then(Value::as_i64)
        .ok_or_else(|| "missing formatVersion".to_owned())?;
    if format_version != FULL_BACKUP_FORMAT_VERSION {
        return Err(format!("unsupported formatVersion {format_version}"));
    }

    let exported_at = value
        .get("exportedAt")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing exportedAt".to_owned())?
        .to_owned();

    let portfolios_value = value
        .get("portfolios")
        .and_then(Value::as_array)
        .ok_or_else(|| "portfolios must be an array".to_owned())?;
    if portfolios_value.is_empty() {
        return Err("portfolios must not be empty".to_owned());
    }
    let mut portfolios = Vec::with_capacity(portfolios_value.len());
    for doc in portfolios_value {
        portfolios.push(sanitize_portfolio_document(doc)?);
    }

    let active_portfolio_id = value
        .get("activePortfolioId")
        .and_then(Value::as_str)
        .map(str::to_owned);

    let statements = parse_statements(value.get("statements"))?;

    Ok(ValidatedBackupV2 {
        exported_at,
        active_portfolio_id,
        portfolios,
        statements,
    })
}

fn parse_statements(value: Option<&Value>) -> Result<Vec<BackupStatementEntry>, String> {
    let statements_value = value
        .and_then(Value::as_array)
        .ok_or_else(|| "statements must be an array".to_owned())?;

    let mut statements = Vec::with_capacity(statements_value.len());
    for entry in statements_value {
        let file_name = entry
            .get("fileName")
            .and_then(Value::as_str)
            .ok_or_else(|| "statement.fileName must be a string".to_owned())?;
        let content = entry
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| "statement.content must be a string".to_owned())?;
        statements.push(BackupStatementEntry {
            file_name: sanitize_statement_file_name(file_name)?,
            content: content.to_owned(),
        });
    }

    Ok(statements)
}

pub fn sanitize_portfolio_document(value: &Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "portfolio must be a JSON object".to_owned())?;

    let version = object.get("version").and_then(Value::as_i64).unwrap_or(1);
    if version != 1 {
        return Err(format!("unsupported portfolio version {version}"));
    }

    let mut normalized = object.clone();
    normalized.insert("version".to_owned(), Value::from(1));
    if !normalized.contains_key("updatedAt") {
        normalized.insert(
            "updatedAt".to_owned(),
            Value::String(chrono::Utc::now().to_rfc3339()),
        );
    }

    Ok(Value::Object(normalized))
}

pub fn sanitize_statement_file_name(file_name: &str) -> Result<String, String> {
    let base = file_name
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_owned();
    if base.is_empty() || base.starts_with('.') {
        return Err("invalid statement file name".to_owned());
    }
    if !base.to_ascii_lowercase().ends_with(".csv") {
        return Err("only CSV statement files are supported".to_owned());
    }
    if base.len() > 255 {
        return Err("statement file name is too long".to_owned());
    }
    Ok(base)
}

pub fn sanitize_broker_file_name(file_name: &str) -> Result<String, String> {
    let base = file_name
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_owned();
    if base.is_empty() || base.starts_with('.') {
        return Err("invalid broker import file name".to_owned());
    }
    let lower = base.to_ascii_lowercase();
    if !(lower.ends_with(".html") || lower.ends_with(".json") || lower.ends_with(".csv")) {
        return Err("broker import must be .html, .json, or .csv".to_owned());
    }
    if base.len() > 255 {
        return Err("broker import file name is too long".to_owned());
    }
    Ok(base)
}

/// pickTaxProfile: налоговый профиль не затираем пустым (зарплата/год живут только на сервере).
pub fn pick_tax_profile(incoming: Option<&Value>, existing: Option<&Value>) -> Option<Value> {
    let incoming_filled = incoming.and_then(Value::as_object).is_some_and(|o| {
        (o.get("annualIncome").and_then(Value::as_f64).unwrap_or(0.0) > 0.0)
            || o.get("taxYear").is_some_and(Value::is_number)
    });
    if !incoming_filled {
        return existing.cloned().or_else(|| incoming.cloned());
    }

    let mut merged = existing
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(inc) = incoming.and_then(Value::as_object) {
        for (key, val) in inc {
            merged.insert(key.clone(), val.clone());
        }
    }
    Some(Value::Object(merged))
}

/// nonEmptyArray: пустой список из «чужого» браузера не стирает серверные данные.
pub fn non_empty_array(incoming: Option<&Value>, existing: Option<&Value>) -> Value {
    if let Some(arr) = incoming.and_then(Value::as_array) {
        if !arr.is_empty() {
            return Value::Array(arr.clone());
        }
    }
    if let Some(arr) = existing.and_then(Value::as_array) {
        return Value::Array(arr.clone());
    }
    Value::Array(
        incoming
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    )
}

/// hasCustomAssets: кастомные активы считаются заполненными, если есть items или otherDebts.
pub fn has_custom_assets(assets: Option<&Value>) -> bool {
    let Some(obj) = assets.and_then(Value::as_object) else {
        return false;
    };
    let items = obj
        .get("items")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let debts = obj
        .get("otherDebts")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    items > 0 || debts > 0
}

/// mergePushedDocument: непустые значения клиента побеждают, пустые — остаются серверные.
pub fn merge_pushed_document(existing: Option<&Value>, incoming: &Value) -> Value {
    let base = incoming.as_object().cloned().unwrap_or_default();
    let Some(existing_obj) = existing.and_then(Value::as_object) else {
        let mut doc = base;
        doc.entry("id".to_owned())
            .or_insert_with(|| Value::String("default".to_owned()));
        return Value::Object(doc);
    };

    let mut merged = existing_obj.clone();
    for (key, val) in &base {
        merged.insert(key.clone(), val.clone());
    }

    let id = base
        .get("id")
        .filter(|v| v.is_string())
        .cloned()
        .unwrap_or_else(|| Value::String("default".to_owned()));
    merged.insert("id".to_owned(), id);

    // title / groupId / brokerReport: nullish-коалесценция (null/отсутствие → серверное).
    for field in ["title", "groupId", "brokerReport"] {
        match base.get(field).cloned() {
            Some(v) if !v.is_null() => {
                merged.insert(field.to_owned(), v);
            }
            Some(_) => match existing_obj.get(field).cloned() {
                Some(ev) => {
                    merged.insert(field.to_owned(), ev);
                }
                None => {
                    merged.remove(field);
                }
            },
            None => {}
        }
    }

    match pick_tax_profile(base.get("taxProfile"), existing_obj.get("taxProfile")) {
        Some(v) => {
            merged.insert("taxProfile".to_owned(), v);
        }
        None => {
            merged.remove("taxProfile");
        }
    }

    if has_custom_assets(base.get("customAssets")) {
        if let Some(v) = base.get("customAssets") {
            merged.insert("customAssets".to_owned(), v.clone());
        }
    } else if let Some(v) = existing_obj.get("customAssets") {
        merged.insert("customAssets".to_owned(), v.clone());
    } else {
        merged.remove("customAssets");
    }

    for field in [
        "brokerAccounts",
        "brokerSnapshots",
        "debtBalanceHistory",
        "forecastPlans",
    ] {
        let v = non_empty_array(base.get(field), existing_obj.get(field));
        merged.insert(field.to_owned(), v);
    }

    // lastBrokerFileName: || — пустая строка/отсутствие → серверное значение.
    let last = match base.get("lastBrokerFileName") {
        Some(Value::String(s)) if !s.is_empty() => Some(Value::String(s.clone())),
        _ => None,
    };
    match last.or_else(|| existing_obj.get("lastBrokerFileName").cloned()) {
        Some(v) => {
            merged.insert("lastBrokerFileName".to_owned(), v);
        }
        None => {
            merged.remove("lastBrokerFileName");
        }
    }

    Value::Object(merged)
}

/// applyFullBackup: документ перезаписывается, но пустой taxProfile не затирает серверный.
pub fn restore_portfolio_document(existing: Option<&Value>, incoming: &Value) -> Value {
    let mut doc = incoming
        .as_object()
        .cloned()
        .map(Value::Object)
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));

    if let Value::Object(obj) = &mut doc {
        obj.entry("id".to_owned())
            .or_insert_with(|| Value::String("default".to_owned()));
        obj.insert("version".to_owned(), Value::from(1));
        match pick_tax_profile(
            incoming.get("taxProfile"),
            existing.and_then(|e| e.get("taxProfile")),
        ) {
            Some(tp) => {
                obj.insert("taxProfile".to_owned(), tp);
            }
            None => {
                obj.remove("taxProfile");
            }
        }
    }

    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_backup_v1_shape() {
        let backup = json!({
            "formatVersion": 1,
            "exportedAt": "2026-01-01T00:00:00.000Z",
            "portfolio": { "version": 1, "updatedAt": "2026-01-01T00:00:00.000Z" },
            "statements": [{ "fileName": "sample.csv", "content": "a,b\n1,2" }]
        });
        let validated = validate_backup_v1(&backup).expect("valid backup");
        assert_eq!(validated.statements.len(), 1);
    }

    #[test]
    fn accepts_backup_v2_shape() {
        let backup = json!({
            "formatVersion": 2,
            "exportedAt": "2026-01-01T00:00:00.000Z",
            "activePortfolioId": "default",
            "portfolios": [
                { "id": "default", "version": 1, "title": "Основной" }
            ],
            "statements": [{ "fileName": "sample.csv", "content": "a,b\n1,2" }]
        });
        let validated = validate_backup_v2(&backup).expect("valid backup");
        assert_eq!(validated.portfolios.len(), 1);
        assert_eq!(validated.active_portfolio_id.as_deref(), Some("default"));
    }

    #[test]
    fn dispatches_v1_and_v2_by_format_version() {
        let v1 = json!({
            "formatVersion": 1,
            "exportedAt": "2026-01-01T00:00:00.000Z",
            "portfolio": { "version": 1 },
            "statements": []
        });
        let v2 = json!({
            "formatVersion": 2,
            "exportedAt": "2026-01-01T00:00:00.000Z",
            "portfolios": [{ "version": 1 }],
            "statements": []
        });
        assert!(matches!(
            validate_backup(&v1).unwrap(),
            ValidatedBackup::V1(_)
        ));
        assert!(matches!(
            validate_backup(&v2).unwrap(),
            ValidatedBackup::V2(_)
        ));
        assert!(validate_backup(&json!({ "formatVersion": 3 })).is_err());
    }

    #[test]
    fn rejects_v2_empty_portfolios() {
        let backup = json!({
            "formatVersion": 2,
            "exportedAt": "2026-01-01T00:00:00.000Z",
            "portfolios": [],
            "statements": []
        });
        assert!(validate_backup_v2(&backup).is_err());
    }

    #[test]
    fn rejects_v2_non_object_portfolio() {
        let backup = json!({
            "formatVersion": 2,
            "exportedAt": "2026-01-01T00:00:00.000Z",
            "portfolios": ["not-an-object"],
            "statements": []
        });
        assert!(validate_backup_v2(&backup).is_err());
    }

    #[test]
    fn rejects_non_csv_statement_names() {
        assert!(sanitize_statement_file_name("evil.txt").is_err());
        assert!(sanitize_statement_file_name(".hidden.csv").is_err());
    }

    #[test]
    fn pick_tax_profile_keeps_existing_when_incoming_empty() {
        let existing = json!({ "annualIncome": 3_000_000, "taxYear": 2027 });
        let incoming = json!({});
        let merged = pick_tax_profile(Some(&incoming), Some(&existing)).unwrap();
        assert_eq!(merged["annualIncome"], 3_000_000);
        assert_eq!(merged["taxYear"], 2027);
    }

    #[test]
    fn pick_tax_profile_incoming_wins_when_filled() {
        let existing = json!({ "annualIncome": 3_000_000, "taxYear": 2027, "paidNdfl": 100 });
        let incoming = json!({ "annualIncome": 5_000_000 });
        let merged = pick_tax_profile(Some(&incoming), Some(&existing)).unwrap();
        assert_eq!(merged["annualIncome"], 5_000_000);
        // непустые серверные поля сохраняются при слиянии
        assert_eq!(merged["taxYear"], 2027);
        assert_eq!(merged["paidNdfl"], 100);
    }

    #[test]
    fn non_empty_array_keeps_existing_when_incoming_empty() {
        let existing = json!([{ "id": "a" }]);
        let incoming = json!([]);
        let merged = non_empty_array(Some(&incoming), Some(&existing));
        assert_eq!(merged.as_array().unwrap().len(), 1);
    }

    #[test]
    fn non_empty_array_incoming_wins_when_filled() {
        let existing = json!([{ "id": "a" }]);
        let incoming = json!([{ "id": "b" }, { "id": "c" }]);
        let merged = non_empty_array(Some(&incoming), Some(&existing));
        assert_eq!(merged.as_array().unwrap().len(), 2);
    }

    #[test]
    fn merge_preserves_tax_profile_and_arrays_when_incoming_empty() {
        let existing = json!({
            "id": "default",
            "version": 1,
            "title": "Основной",
            "taxProfile": { "annualIncome": 3_000_000, "taxYear": 2027 },
            "brokerAccounts": [{ "id": "acct", "fileName": "a.html" }],
            "customAssets": { "items": [], "otherDebts": [] },
            "brokerReport": null,
            "brokerSnapshots": [],
            "debtBalanceHistory": [],
            "forecastPlans": [],
            "lastBrokerFileName": "portfolio.html"
        });
        let incoming = json!({
            "id": "default",
            "version": 1,
            "title": "Основной",
            "brokerAccounts": [],
            "customAssets": { "items": [], "otherDebts": [] },
            "brokerReport": null,
            "brokerSnapshots": [],
            "debtBalanceHistory": [],
            "forecastPlans": [],
            "lastBrokerFileName": ""
        });
        let merged = merge_pushed_document(Some(&existing), &incoming);
        let obj = merged.as_object().unwrap();
        assert_eq!(obj["taxProfile"]["annualIncome"], 3_000_000);
        assert_eq!(obj["taxProfile"]["taxYear"], 2027);
        assert_eq!(obj["brokerAccounts"].as_array().unwrap().len(), 1);
        assert_eq!(obj["lastBrokerFileName"], "portfolio.html");
    }

    #[test]
    fn restore_keeps_existing_tax_profile_when_incoming_empty() {
        let existing =
            json!({ "id": "default", "version": 1, "taxProfile": { "annualIncome": 3_000_000 } });
        let incoming = json!({ "id": "default", "version": 1, "title": "Восстановленный" });
        let restored = restore_portfolio_document(Some(&existing), &incoming);
        assert_eq!(restored["title"], "Восстановленный");
        assert_eq!(restored["taxProfile"]["annualIncome"], 3_000_000);
        assert_eq!(restored["version"], 1);
    }
}
