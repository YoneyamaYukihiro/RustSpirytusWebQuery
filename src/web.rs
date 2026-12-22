//! API 共通の部品。エラー応答、バインド変数付き SQL の組み立て、入力値の検証。

use crate::db::{DbError, DbTarget, QueryResult};
use axum::{http::StatusCode, response::{IntoResponse, Response}, Json};
use serde_json::{json, Map, Value};

/// API のエラー。移行元と同じく `{"error": "..."}` の JSON で返す。
#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub String);

impl ApiError {
    pub fn bad_request(message: impl Into<String>) -> ApiError { ApiError(StatusCode::BAD_REQUEST, message.into()) }
    pub fn not_found(message: impl Into<String>) -> ApiError { ApiError(StatusCode::NOT_FOUND, message.into()) }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response { (self.0, Json(json!({ "error": self.1 }))).into_response() }
}

impl From<DbError> for ApiError {
    fn from(error: DbError) -> ApiError {
        let status = match error {
            DbError::NotConfigured(_) => StatusCode::SERVICE_UNAVAILABLE,
            DbError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
            DbError::Limit(_) => StatusCode::UNPROCESSABLE_ENTITY,
            DbError::Driver(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError(status, error.to_string())
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// 空白だけの値は未指定として扱う。
pub fn present(value: &Option<String>) -> Option<&str> { value.as_deref().map(str::trim).filter(|v| !v.is_empty()) }

/// 照会画面の DB 切替（本番・開発・PAT）。
pub fn oracle_target(value: &Option<String>) -> ApiResult<DbTarget> {
    DbTarget::from_oracle_param(value.as_deref()).ok_or_else(|| ApiError::bad_request("target は spirytus / spirytus_deve / spirytus_pat のいずれかを指定してください。"))
}

/// バインド変数付きの SQL。値は SQL 文字列に埋め込まず、すべてバインドする。
/// Oracle はプレースホルダーを出現順に `:p1, :p2 …`、MySQL は `?` とする。
pub struct Sql { pub text: String, pub params: Vec<String>, oracle: bool }

impl Sql {
    pub fn oracle(text: &str) -> Sql { Sql { text: text.to_owned(), params: Vec::new(), oracle: true } }
    pub fn mysql(text: &str) -> Sql { Sql { text: text.to_owned(), params: Vec::new(), oracle: false } }
    pub fn push(&mut self, text: &str) -> &mut Sql { self.text.push_str(text); self }
    pub fn bind(&mut self, value: impl Into<String>) -> &mut Sql {
        self.params.push(value.into());
        if self.oracle { self.text.push_str(&format!(":p{}", self.params.len())); } else { self.text.push('?'); }
        self
    }
}

/// 日付・日時を Oracle の `TO_DATE(..., 'YYYY/MM/DD HH24:MI:SS')` 用の形式にそろえる。
/// `YYYY/MM/DD`、`YYYY-MM-DD` と、続く ` HH:MM[:SS]` または `THH:MM[:SS]` を受け付ける。
pub fn normalize_datetime(input: &str) -> Option<String> {
    let input = input.trim();
    let (date, time) = match input.split_once([' ', 'T']) { Some((d, t)) => (d, Some(t.trim())), None => (input, None) };
    let parts: Vec<&str> = date.split(['/', '-']).collect();
    if parts.len() != 3 || parts[0].len() != 4 { return None; }
    let number = |s: &str| -> Option<u32> { if s.is_empty() || s.len() > 2 && s.len() != 4 || !s.bytes().all(|b| b.is_ascii_digit()) { None } else { s.parse().ok() } };
    let (y, m, d) = (number(parts[0])?, number(parts[1])?, number(parts[2])?);
    let month = time::Month::try_from(u8::try_from(m).ok()?).ok()?;
    time::Date::from_calendar_date(i32::try_from(y).ok()?, month, u8::try_from(d).ok()?).ok()?;
    let (h, mi, s) = match time.filter(|t| !t.is_empty()) {
        None => (0, 0, 0),
        Some(t) => {
            let p: Vec<&str> = t.split(':').collect();
            if !(2..=3).contains(&p.len()) || p.iter().any(|v| v.len() > 2) { return None; }
            let h = number(p[0])?; let mi = number(p[1])?; let s = if p.len() == 3 { number(p[2])? } else { 0 };
            if h > 23 || mi > 59 || s > 59 { return None; }
            (h, mi, s)
        }
    };
    Some(format!("{y:04}/{m:02}/{d:02} {h:02}:{mi:02}:{s:02}"))
}

pub fn required_datetime(value: &Option<String>, name: &str) -> ApiResult<String> {
    let raw = present(value).ok_or_else(|| ApiError::bad_request(format!("{name} は必須です。(例: 2025/01/01 00:00:00)")))?;
    normalize_datetime(raw).ok_or_else(|| ApiError::bad_request(format!("{name} の日時形式が正しくありません。(例: 2025/01/01 00:00:00)")))
}

pub fn optional_datetime(value: &Option<String>, name: &str) -> ApiResult<Option<String>> {
    match present(value) {
        None => Ok(None),
        Some(raw) => normalize_datetime(raw).map(Some).ok_or_else(|| ApiError::bad_request(format!("{name} の日時形式が正しくありません。(例: 2025/01/01 00:00:00)"))),
    }
}

/// 終了日を排他的な上限にする。日付のみは翌日 0 時、日時は指定した秒の末尾まで含む。
pub fn optional_end_exclusive(value: &Option<String>, name: &str) -> ApiResult<Option<String>> {
    let Some(raw) = present(value) else { return Ok(None); };
    let normalized = normalize_datetime(raw).ok_or_else(|| ApiError::bad_request(format!("{name} の日時形式が正しくありません。")))?;
    let parts: Vec<u32> = normalized.split(['/', ' ', ':']).map(|s| s.parse::<u32>().unwrap()).collect();
    let date = time::Date::from_calendar_date(parts[0] as i32, time::Month::try_from(parts[1] as u8).unwrap(), parts[2] as u8).unwrap();
    let dt = date.with_hms(parts[3] as u8, parts[4] as u8, parts[5] as u8).unwrap();
    let interval = if raw.contains(' ') || raw.contains('T') { time::Duration::seconds(1) } else { time::Duration::days(1) };
    let end = dt.checked_add(interval).ok_or_else(|| ApiError::bad_request(format!("{name} が範囲外です。")))?;
    Ok(Some(format!("{:04}/{:02}/{:02} {:02}:{:02}:{:02}", end.year(), u8::from(end.month()), end.day(), end.hour(), end.minute(), end.second())))
}

/// 列名をキーにした行オブジェクトの配列にする。NULL は `null_text` に置き換える。
pub fn rows_as_objects(result: &QueryResult, null_text: &str) -> Vec<Value> {
    result.rows.iter().map(|row| {
        let mut map = Map::new();
        for (i, column) in result.columns.iter().enumerate() {
            map.insert(column.clone(), Value::String(row.get(i).cloned().flatten().unwrap_or_else(|| null_text.to_owned())));
        }
        Value::Object(map)
    }).collect()
}

/// 移行元の DynamicQueryResult（columns と rows）の形式。
pub fn dynamic_result(result: &QueryResult) -> Value {
    json!({ "columns": result.columns, "rows": rows_as_objects(result, "\u{3000}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_builder_uses_sequential_placeholders() {
        let mut sql = Sql::oracle("SELECT * FROM lot WHERE sb_id = ");
        sql.bind("2A0").push(" AND lot_id LIKE ").bind("AB").push(" || '%'");
        assert_eq!(sql.text, "SELECT * FROM lot WHERE sb_id = :p1 AND lot_id LIKE :p2 || '%'");
        assert_eq!(sql.params, vec!["2A0", "AB"]);
        let mut sql = Sql::mysql("SELECT 1 WHERE a = ");
        sql.bind("x");
        assert_eq!(sql.text, "SELECT 1 WHERE a = ?");
    }

    #[test]
    fn datetimes_are_normalized_and_validated() {
        assert_eq!(normalize_datetime("2025/01/31").as_deref(), Some("2025/01/31 00:00:00"));
        assert_eq!(normalize_datetime("2025-1-5 23:59:59").as_deref(), Some("2025/01/05 23:59:59"));
        assert_eq!(normalize_datetime("2025-01-05T08:30").as_deref(), Some("2025/01/05 08:30:00"));
        for bad in ["", "2025/02/30", "2025/13/01", "25/01/01", "2025/01/01 24:00:00", "2025/01/01' OR '1'='1", "2025/01/01 1:2:3:4"] {
            assert_eq!(normalize_datetime(bad), None, "{bad}");
        }
    }

    #[test]
    fn end_dates_are_exclusive_without_extra_day_for_timestamps() {
        assert_eq!(optional_end_exclusive(&Some("2025/01/31".into()), "eDate").unwrap().as_deref(), Some("2025/02/01 00:00:00"));
        assert_eq!(optional_end_exclusive(&Some("2025/01/31 23:59:59".into()), "eDate").unwrap().as_deref(), Some("2025/02/01 00:00:00"));
        assert_eq!(optional_end_exclusive(&Some("2025/01/31 12:30:00".into()), "eDate").unwrap().as_deref(), Some("2025/01/31 12:30:01"));
        assert!(optional_end_exclusive(&Some("2025/02/30".into()), "eDate").is_err());
    }

    #[test]
    fn dynamic_rows_keep_column_order_and_null_text() {
        let result = QueryResult { columns: vec!["Z".into(), "A".into()], rows: vec![vec![Some("1".into()), None]], truncated: false };
        let value = dynamic_result(&result);
        assert_eq!(value.to_string(), r#"{"columns":["Z","A"],"rows":[{"Z":"1","A":"　"}]}"#);
    }
}
