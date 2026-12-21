//! ロット照会（移行元 LotApiController / LotService / SwqLot.razor）と PD 一覧（MasterRecipeService）。

use crate::{db::QueryResult, web::{oracle_target, present, ApiError, ApiResult, Sql}, AppState};
use axum::{extract::{Query, State}, Json};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LotParams { pub sb_id: Option<String>, pub pd_id: Option<String>, pub lot_id: Option<String>, pub target: Option<String> }

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LotDto { sb_id: String, pd_id: String, lot_id: String, screen_size: String, flow_class: String, lp_flag: String, cf_flag: String, va_flag: String }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LotStatusDto { sb_id: String, lot_id: String, op_id: String, step_id: String, wf_qty: String, stop_flag: String, hold_flag: String, priority: String, grb_class: String }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LotEventHistoryDto { entry_time: String, lot_id: String, lot_event_id: String, sb_id: String, pd_id: String, op_id: String, step_id: String, wp_id: String }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObanHistoryDto { sb_id: String, lot_id: String, oban_id: String, entry_time: String }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdDto { sb_id: String, pd_id: String, pd_name: String }

fn t(row: &[Option<String>], i: usize) -> String { QueryResult::text(row, i) }

/// ロット一覧の SQL。PD ID は前方一致、ロット ID は部分一致。
pub fn lot_list_sql(sb_id: &str, pd_id: Option<&str>, lot_id: Option<&str>) -> Sql {
    let mut sql = Sql::oracle("SELECT sb_id, pd_id, lot_id, screen_size, flow_class, lp_flag, cf_flag, va_flag FROM lot WHERE sb_id = ");
    sql.bind(sb_id);
    if let Some(pd) = pd_id { sql.push(" AND pd_id LIKE ").bind(pd).push(" || '%'"); }
    if let Some(lot) = lot_id { sql.push(" AND lot_id LIKE '%' || ").bind(lot).push(" || '%'"); }
    sql.push(" ORDER BY lot_id");
    sql
}

/// GET /api/lot — ロット一覧。
pub async fn list(State(state): State<AppState>, Query(p): Query<LotParams>) -> ApiResult<Json<Vec<LotDto>>> {
    let sb_id = present(&p.sb_id).ok_or_else(|| ApiError::bad_request("sbId は必須です。"))?;
    let (pd_id, lot_id) = (present(&p.pd_id), present(&p.lot_id));
    if pd_id.is_none() && lot_id.is_none() { return Err(ApiError::bad_request("pdId または lotId を指定してください。")); }
    let target = oracle_target(&p.target)?;
    let sql = lot_list_sql(sb_id, pd_id, lot_id);
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| LotDto { sb_id: t(r, 0), pd_id: t(r, 1), lot_id: t(r, 2), screen_size: t(r, 3), flow_class: t(r, 4), lp_flag: t(r, 5), cf_flag: t(r, 6), va_flag: t(r, 7) }).collect()))
}

fn sb_and_lot(p: &LotParams) -> ApiResult<(&str, &str)> {
    match (present(&p.sb_id), present(&p.lot_id)) { (Some(s), Some(l)) => Ok((s, l)), _ => Err(ApiError::bad_request("sbId と lotId は必須です。")) }
}

/// GET /api/lot/status — ロットステータス。
/// 列名は移行元のタイムチャート用 SQL（lot_status.wf_quantity 等、grb_class は lot）に合わせる。
pub async fn status(State(state): State<AppState>, Query(p): Query<LotParams>) -> ApiResult<Json<LotStatusDto>> {
    let (sb_id, lot_id) = sb_and_lot(&p)?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT b.sb_id, b.lot_id, b.op_id, b.step_id, b.wf_quantity, b.lot_stop_flag, b.lot_hold_flag, b.lot_priority, a.grb_class FROM lot_status b LEFT JOIN lot a ON a.sb_id = b.sb_id AND a.lot_id = b.lot_id WHERE b.sb_id = ");
    sql.bind(sb_id).push(" AND b.lot_id = ").bind(lot_id).push(" AND ROWNUM = 1");
    let result = state.db.query(target, &sql.text, &sql.params, Some(1)).await?;
    let r = result.rows.first().ok_or_else(|| ApiError::not_found("ロットが見つかりません。"))?;
    Ok(Json(LotStatusDto { sb_id: t(r, 0), lot_id: t(r, 1), op_id: t(r, 2), step_id: t(r, 3), wf_qty: t(r, 4), stop_flag: t(r, 5), hold_flag: t(r, 6), priority: t(r, 7), grb_class: t(r, 8) }))
}

/// GET /api/lot/history — ロットイベント履歴（新しい順）。
pub async fn history(State(state): State<AppState>, Query(p): Query<LotParams>) -> ApiResult<Json<Vec<LotEventHistoryDto>>> {
    let (sb_id, lot_id) = sb_and_lot(&p)?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT TO_CHAR(entry_time, 'YYYY-MM-DD\"T\"HH24:MI:SS'), lot_id, lot_event_id, sb_id, pd_id, op_id, step_id, wp_id FROM collection_lot_event_history_ilm WHERE sb_id = ");
    sql.bind(sb_id).push(" AND lot_id = ").bind(lot_id).push(" ORDER BY entry_time DESC");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| LotEventHistoryDto { entry_time: t(r, 0), lot_id: t(r, 1), lot_event_id: t(r, 2), sb_id: t(r, 3), pd_id: t(r, 4), op_id: t(r, 5), step_id: t(r, 6), wp_id: t(r, 7) }).collect()))
}

/// GET /api/lot/oban — オバン履歴（新しい順）。
pub async fn oban(State(state): State<AppState>, Query(p): Query<LotParams>) -> ApiResult<Json<Vec<ObanHistoryDto>>> {
    let (sb_id, lot_id) = sb_and_lot(&p)?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT sb_id, lot_id, oban_id, TO_CHAR(entry_time, 'YYYY-MM-DD\"T\"HH24:MI:SS') FROM oban_history WHERE sb_id = ");
    sql.bind(sb_id).push(" AND lot_id = ").bind(lot_id).push(" ORDER BY entry_time DESC");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| ObanHistoryDto { sb_id: t(r, 0), lot_id: t(r, 1), oban_id: t(r, 2), entry_time: t(r, 3) }).collect()))
}

/// GET /api/master/pd — PD 一覧（タイムチャートの入力補助）。
pub async fn pd_list(State(state): State<AppState>, Query(p): Query<LotParams>) -> ApiResult<Json<Vec<PdDto>>> {
    let sb_id = present(&p.sb_id).ok_or_else(|| ApiError::bad_request("sbId は必須です。"))?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT sb_id, pd_id, pd_name FROM pd WHERE sb_id = ");
    sql.bind(sb_id).push(" ORDER BY pd_id");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| PdDto { sb_id: t(r, 0), pd_id: t(r, 1), pd_name: t(r, 2) }).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lot_list_binds_all_inputs() {
        let sql = lot_list_sql("2A0", Some("PD'1"), Some("L1"));
        assert_eq!(sql.params, vec!["2A0", "PD'1", "L1"]);
        assert!(sql.text.contains("pd_id LIKE :p2 || '%'"));
        assert!(sql.text.contains("lot_id LIKE '%' || :p3 || '%'"));
        assert!(!sql.text.contains("PD'1"));
        let sql = lot_list_sql("2A0", None, Some("L1"));
        assert!(sql.text.contains("lot_id LIKE '%' || :p2"));
    }
}
