//! 汎用 SQL 実行（移行元 GeneralApiController / General.razor）。
//! Excel WebQuery 用に JSON 形式と HTML テーブル形式（id="swqTable"）を提供する。
//! 実行できるのは SELECT / WITH で始まる 1 文のみで、DB 側でも読み取り専用トランザクションで実行する。

use crate::{db::{DbError, DbTarget, QueryResult}, web::{rows_as_objects, ApiError, ApiResult}, AppState};
use axum::{extract::{Query, State}, http::header, response::{IntoResponse, Response}, Json};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize, Default)]
pub struct GeneralParams { pub schema: Option<String>, pub sql: Option<String>, pub procedure: Option<String> }

#[derive(Deserialize)]
pub struct GeneralBody { pub schema: Option<String>, pub sql: String }

/// SELECT / WITH 文だけを受け付け、末尾のセミコロンを取り除く。
pub fn validate_select(sql: &str) -> Result<String, &'static str> {
    let trimmed = sql.trim().trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    if trimmed.is_empty() { return Err("sql パラメータが必要です。"); }
    let upper = trimmed.to_ascii_uppercase();
    if !(upper.starts_with("SELECT") || upper.starts_with("WITH")) { return Err("SELECT / WITH 文のみ実行できます。"); }
    Ok(trimmed.to_owned())
}

async fn run(state: &AppState, schema: &str, sql: &str) -> ApiResult<(DbTarget, QueryResult)> {
    let sql = validate_select(sql).map_err(ApiError::bad_request)?;
    let target = DbTarget::from_schema(schema).ok_or_else(|| ApiError::bad_request("不明な schema です。"))?;
    let result = state.db.query(target, &sql, &[], Some(state.max_rows)).await
        // 移行元と同じく、SQL の誤りは利用者が直せるよう 400 とメッセージで返す。
        .map_err(|e| match e { DbError::Driver(_) => ApiError::bad_request(e.to_string()), other => ApiError::from(other) })?;
    Ok((target, result))
}

fn json_response(schema: &str, result: &QueryResult) -> Json<Value> {
    Json(json!({ "schema": schema, "columns": result.columns, "rows": rows_as_objects(result, ""), "count": result.rows.len(), "truncated": result.truncated }))
}

/// GET /api/general — JSON 形式。
pub async fn query_json(State(state): State<AppState>, Query(params): Query<GeneralParams>) -> ApiResult<Json<Value>> {
    let schema = params.schema.unwrap_or_else(|| "spirytus".into());
    let sql = params.sql.unwrap_or_default();
    if sql.trim().is_empty() && params.procedure.as_deref().is_some_and(|p| !p.trim().is_empty()) {
        return Err(ApiError::bad_request("procedure の実行には対応していません。sql を指定してください。"));
    }
    let (_, result) = run(&state, &schema, &sql).await?;
    Ok(json_response(&schema, &result))
}

/// POST /api/general — 画面からの長い SQL 用。応答は GET と同じ。
pub async fn query_json_post(State(state): State<AppState>, Json(body): Json<GeneralBody>) -> ApiResult<Json<Value>> {
    let schema = body.schema.unwrap_or_else(|| "spirytus".into());
    let (_, result) = run(&state, &schema, &body.sql).await?;
    Ok(json_response(&schema, &result))
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c { '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"), '"' => out.push_str("&quot;"), '\'' => out.push_str("&#39;"), _ => out.push(c) }
    }
    out
}

fn html_page(body: &str) -> Response {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], format!("<!DOCTYPE html><html><head><meta charset='utf-8'></head><body>{body}</body></html>")).into_response()
}

/// 結果を HTML テーブルにする。旧形式の Excel WebQuery は id="swqTable" の表を取り込む。
pub fn render_table(result: &QueryResult, fetched_at: &str) -> String {
    let mut html = String::new();
    html.push_str("<!DOCTYPE html><html><head><meta charset='utf-8'>\n");
    html.push_str("<style>table{border-collapse:collapse;font-family:Arial,sans-serif;font-size:12px;}\n");
    html.push_str("th{background:#C8E6C9;border:1px solid #9E9E9E;padding:4px 8px;white-space:nowrap;}\n");
    html.push_str("td{border:1px solid #E0E0E0;padding:3px 8px;white-space:nowrap;}\n");
    html.push_str("tr:nth-child(even){background:#F9FBE7;}</style></head><body>\n");
    html.push_str("<table id='swqTable'>\n");
    if result.rows.is_empty() {
        html.push_str("<tbody><tr><td>データがありません</td></tr></tbody>\n");
    } else {
        html.push_str("<thead><tr><th>No.</th>");
        for column in &result.columns { html.push_str(&format!("<th>{}</th>", escape_html(column))); }
        html.push_str("</tr></thead><tbody>\n");
        for (no, row) in result.rows.iter().enumerate() {
            html.push_str(&format!("<tr><td align='right'>{}</td>", no + 1));
            for i in 0..result.columns.len() { html.push_str(&format!("<td>{}</td>", escape_html(&QueryResult::text(row, i)))); }
            html.push_str("</tr>\n");
        }
        html.push_str("</tbody>\n");
    }
    html.push_str("</table>\n");
    let note = if result.truncated { "（上限を超えたため以降を省略）" } else { "" };
    html.push_str(&format!("<p style='font-size:11px;color:#888;'>件数: {}{note} / 取得日時: {fetched_at}</p>\n", result.rows.len()));
    html.push_str("</body></html>\n");
    html
}

fn table_response(result: &QueryResult, fetched_at: &str) -> Response {
    if result.truncated {
        return html_page("<table id='swqTable'><tbody><tr><td>ERROR: 検索結果が上限を超えました。検索条件を絞ってください。</td></tr></tbody></table>");
    }
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], render_table(result, fetched_at)).into_response()
}

/// 日本時間（UTC+09:00）の現在日時。
pub fn now_jst() -> String {
    let now = time::OffsetDateTime::now_utc().to_offset(time::UtcOffset::from_hms(9, 0, 0).expect("固定の時差"));
    format!("{:04}/{:02}/{:02} {:02}:{:02}:{:02}", now.year(), u8::from(now.month()), now.day(), now.hour(), now.minute(), now.second())
}

/// GET /api/general/table — HTML テーブル形式。エラーも HTML で返す（Excel で内容を確認できるようにする）。
pub async fn query_table(State(state): State<AppState>, Query(params): Query<GeneralParams>) -> Response {
    let schema = params.schema.unwrap_or_else(|| "spirytus".into());
    let sql = params.sql.unwrap_or_default();
    if validate_select(&sql).is_err() { return html_page("<p>ERROR: SELECT文を指定してください。</p>"); }
    match run(&state, &schema, &sql).await {
        Ok((_, result)) => table_response(&result, &now_jst()),
        Err(error) => html_page(&format!("<p>ERROR: {}</p>", escape_html(&error.1))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_select_and_with_are_accepted() {
        assert_eq!(validate_select("  select * from lot ; ").unwrap(), "select * from lot");
        assert!(validate_select("WITH a AS (SELECT 1 FROM DUAL) SELECT * FROM a").is_ok());
        for bad in ["", "   ", "DELETE FROM lot", "update lot set a=1", "; SELECT 1", "BEGIN NULL; END;"] { assert!(validate_select(bad).is_err(), "{bad}"); }
    }

    #[test]
    fn table_is_escaped_and_numbered() {
        let result = QueryResult { columns: vec!["LOT_ID".into(), "<b>".into()], rows: vec![vec![Some("A&B".into()), None], vec![Some("<script>".into()), Some("x".into())]], truncated: false };
        let html = render_table(&result, "2025/01/01 00:00:00");
        assert!(html.contains("<table id='swqTable'>"));
        assert!(html.contains("<th>&lt;b&gt;</th>"));
        assert!(html.contains("<td align='right'>2</td><td>&lt;script&gt;</td>"));
        assert!(html.contains("<td>A&amp;B</td><td></td>"));
        assert!(html.contains("件数: 2 / 取得日時: 2025/01/01 00:00:00"));
        assert!(!html.contains("<script>"));
        let empty = render_table(&QueryResult::default(), "t");
        assert!(empty.contains("データがありません"));
    }

    #[tokio::test]
    async fn truncated_table_returns_only_an_error_inside_the_excel_table() {
        let result = QueryResult { columns: vec!["ID".into()], rows: vec![vec![Some("partial data".into())]], truncated: true };
        let response = table_response(&result, "now");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains("<table id='swqTable'><tbody><tr><td>ERROR:"));
        assert!(!html.contains("partial data"));
    }
}
