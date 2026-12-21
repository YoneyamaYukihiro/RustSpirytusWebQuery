//! DB 接続確認状況（移行元 DbHealth.razor）とアクション履歴（ActionHistory.razor）。

use crate::{db::{DbInfo, DbTarget, QueryResult}, web::{ApiError, ApiResult}, AppState};
use axum::{extract::{Path, Query, State}, Json};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// GET /api/admin/db — 接続先の一覧（パスワードを除く）。
pub async fn db_list(State(state): State<AppState>) -> Json<Vec<DbInfo>> { Json(state.db.infos().to_vec()) }

#[derive(Deserialize)]
pub struct CheckParams { pub timeout: Option<u64> }

#[derive(Serialize)]
pub struct CheckResult { ok: bool, elapsed_ms: u128, message: String }

/// GET /api/admin/db/{name}/check — 接続確認。タイムアウトは 3〜120 秒（既定 10 秒）。
pub async fn db_check(State(state): State<AppState>, Path(name): Path<String>, Query(p): Query<CheckParams>) -> ApiResult<Json<CheckResult>> {
    let target = DbTarget::from_key(&name).ok_or_else(|| ApiError::not_found("接続先が存在しません。"))?;
    let seconds = p.timeout.unwrap_or(10).clamp(3, 120);
    let started = Instant::now();
    let result = state.db.ping(target, Duration::from_secs(seconds)).await;
    let elapsed_ms = started.elapsed().as_millis();
    Ok(Json(match result {
        Ok(()) => CheckResult { ok: true, elapsed_ms, message: "接続OK".into() },
        Err(e) => {
            let message: String = e.to_string();
            let message = if message.chars().count() > 100 { format!("{}...", message.chars().take(100).collect::<String>()) } else { message };
            CheckResult { ok: false, elapsed_ms, message }
        }
    }))
}

#[derive(Deserialize)]
pub struct HistoryParams { pub limit: Option<u32> }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionHistory { inc_num: String, entry_time: String, schema_name: String, action_name: String, remote_address: String, remote_port: String, comment: String }

/// GET /api/admin/action-history — General の action_history（新しい順、既定 500 件、最大 5000 件）。
pub async fn action_history(State(state): State<AppState>, Query(p): Query<HistoryParams>) -> ApiResult<Json<Vec<ActionHistory>>> {
    let limit = p.limit.unwrap_or(500).clamp(1, 5000);
    let sql = format!("SELECT inc_num, entry_time, schema_name, action_name, remote_address, remote_port, comment FROM action_history ORDER BY inc_num DESC LIMIT {limit}");
    let result = state.db.query(DbTarget::General, &sql, &[], None).await?;
    let t = QueryResult::text;
    Ok(Json(result.rows.iter().map(|r| ActionHistory { inc_num: t(r, 0), entry_time: t(r, 1), schema_name: t(r, 2), action_name: t(r, 3), remote_address: t(r, 4), remote_port: t(r, 5), comment: t(r, 6) }).collect()))
}
