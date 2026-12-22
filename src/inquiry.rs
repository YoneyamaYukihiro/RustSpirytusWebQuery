//! 不良品照会（Pken）、スクラップ照会、タイムチャート。
//! 移行元 PkenService / ScrapService / LotTimeChartService の SQL を、入力値のバインドに置き換えて移植した。

use crate::{db::{DbTarget, QueryResult}, web::{optional_datetime, optional_end_exclusive, oracle_target, present, required_datetime, ApiError, ApiResult, Sql}, AppState};
use axum::{extract::{Query, State}, Json};
use serde::{Deserialize, Serialize};

fn t(row: &[Option<String>], i: usize) -> String { QueryResult::text(row, i) }
const DATE_FORMAT: &str = ", 'YYYY/MM/DD HH24:MI:SS')";

// ------------------------------------------------------------ Pken

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PkenParams { pub lot_id: Option<String>, pub wf_id: Option<String>, pub s_date: Option<String>, pub e_date: Option<String>, pub target: Option<String> }

#[derive(Serialize, Debug, PartialEq)]
pub struct PkenDto {
    #[serde(rename = "lotId")] lot_id: String,
    #[serde(rename = "wfId")] wf_id: String,
    #[serde(rename = "odfWfId")] odf_wf_id: String,
    #[serde(rename = "entryTime")] entry_time: String,
    #[serde(rename = "chipQty")] chip_qty: String,
    #[serde(rename = "chipOutQty")] chip_out_qty: String,
    #[serde(rename = "chipForwardQty")] chip_forward_qty: String,
    #[serde(rename = "item0TE1")] item_0te1: String,
    #[serde(rename = "item0TE2")] item_0te2: String,
    #[serde(rename = "pdId")] pd_id: String,
    #[serde(rename = "screenSizeId")] screen_size_id: String,
}

fn pken_rows(result: &QueryResult) -> Vec<PkenDto> {
    result.rows.iter().map(|r| PkenDto { lot_id: t(r, 0), wf_id: t(r, 1), odf_wf_id: t(r, 2), entry_time: t(r, 3), chip_qty: t(r, 4), chip_out_qty: t(r, 5), chip_forward_qty: t(r, 6), item_0te1: t(r, 7), item_0te2: t(r, 8), pd_id: t(r, 9), screen_size_id: t(r, 10) }).collect()
}

/// 期間条件。終了は排他的な上限。
fn push_period(sql: &mut Sql, column: &str, s_date: &Option<String>, e_date: &Option<String>) {
    if let Some(s) = s_date { sql.push(&format!(" AND {column} >= TO_DATE(")).bind(s.clone()).push(DATE_FORMAT); }
    if let Some(e) = e_date { sql.push(&format!(" AND {column} < TO_DATE(")).bind(e.clone()).push(DATE_FORMAT); }
}

/// PkenDao.selectPkenWorkEndLotMap 相当。WF ID を指定した場合はその WF に絞り込む。
pub fn pken_lot_map_sql(lot_id: &str, wf_id: Option<&str>, s_date: &Option<String>, e_date: &Option<String>) -> Sql {
    let mut sql = Sql::oracle("SELECT aa.lot_id, aa.wf_id, '' AS odf_wf_id, TO_CHAR(aa.pken_work_end, 'YYYY/MM/DD HH24:MI:SS'), \
aa.chip_quantity, aa.chip_out_quantity, aa.chip_forward_quantity, \
NVL(MAX(CASE WHEN bb.item_id = '0TE1' THEN bb.item_count END), 0), \
NVL(MAX(CASE WHEN bb.item_id = '0TE2' THEN bb.item_count END), 0), '' AS pd_id, '' AS screen_size_id \
FROM (SELECT b.lot_id, b.wf_id, b.chip_quantity, b.chip_out_quantity, b.chip_forward_quantity, a.entry_time AS pken_work_end \
FROM spirytus.lot_event_history a \
JOIN spirytus.wf_history b ON b.sb_id = a.sb_id AND b.lot_id = a.lot_id AND b.lot_event_id = 1 \
WHERE a.sb_id = '2A0' AND a.lot_event_id = 6 AND a.wp_id LIKE 'H2PANELGAI%'");
    push_period(&mut sql, "a.entry_time", s_date, e_date);
    sql.push(" AND a.lot_id LIKE ").bind(lot_id).push(" || '%'");
    if let Some(wf) = wf_id { sql.push(" AND b.wf_id = ").bind(wf); }
    sql.push(") aa LEFT JOIN (SELECT b.sb_id, b.lot_id, b.wf_id, b.item_id, COUNT(*) AS item_count FROM (\
SELECT sb_id, lot_id, wf_id, chip_id, MAX(entry_time) AS entry_time FROM spirytus.chip_history WHERE sb_id = '2A0' AND lot_event_id = 12");
    push_period(&mut sql, "entry_time", s_date, e_date);
    sql.push(" GROUP BY sb_id, lot_id, wf_id, chip_id) a \
JOIN spirytus.chip_history b ON b.sb_id = a.sb_id AND b.lot_id = a.lot_id AND b.wf_id = a.wf_id AND b.chip_id = a.chip_id AND b.entry_time = a.entry_time \
AND b.item_id IN ('0TE1','0TE2','0TZ0') GROUP BY b.sb_id, b.lot_id, b.wf_id, b.item_id) bb ON aa.lot_id = bb.lot_id AND aa.wf_id = bb.wf_id \
GROUP BY aa.lot_id, aa.wf_id, aa.pken_work_end, aa.chip_quantity, aa.chip_out_quantity, aa.chip_forward_quantity \
ORDER BY aa.lot_id, aa.wf_id");
    sql
}

/// PkenDao.selectPkenWorkEndWfList 相当。
pub fn pken_wf_list_sql(lot_id: &str, s_date: &Option<String>, e_date: &Option<String>) -> Sql {
    let mut sql = Sql::oracle("SELECT aa.lot_id, bb.wf_id, cc.odf_wf_id, TO_CHAR(aa.pken_work_end, 'YYYY/MM/DD HH24:MI:SS'), \
bb.chip_quantity, bb.chip_out_quantity, bb.chip_forward_quantity, '' AS item_0te1, '' AS item_0te2, dd.pd_id, '' AS screen_size_id \
FROM (SELECT sb_id, lot_id, op_id, step_id, wp_name, entry_time AS pken_work_end FROM spirytus.lot_event_history \
WHERE sb_id = '2A0' AND lot_event_id = 6 AND wp_id LIKE 'H2PANELGAI%'");
    push_period(&mut sql, "entry_time", s_date, e_date);
    sql.push(" AND lot_id LIKE ").bind(lot_id).push(" || '%'");
    sql.push(") aa JOIN spirytus.wf_history bb ON bb.sb_id = aa.sb_id AND bb.lot_id = aa.lot_id AND bb.lot_event_id = 1 \
LEFT JOIN spirytus.wf_map cc ON cc.sb_id = bb.sb_id AND cc.lot_id = bb.lot_id AND cc.wf_id = bb.wf_id \
JOIN spirytus.lot dd ON dd.sb_id = aa.sb_id AND dd.lot_id = aa.lot_id ORDER BY aa.lot_id, bb.wf_id");
    sql
}

fn pken_inputs(p: &PkenParams) -> ApiResult<(&str, Option<String>, Option<String>, DbTarget)> {
    let lot_id = present(&p.lot_id).ok_or_else(|| ApiError::bad_request("lotId は必須です。"))?;
    let start = optional_datetime(&p.s_date, "sDate")?;
    let end = optional_end_exclusive(&p.e_date, "eDate")?;
    if matches!((&start, &end), (Some(s), Some(e)) if s >= e) { return Err(ApiError::bad_request("終了日時は開始日時以降にしてください。")); }
    Ok((lot_id, start, end, oracle_target(&p.target)?))
}

/// GET /api/pken — Pken ロット×WF マップ。
pub async fn pken_lot_map(State(state): State<AppState>, Query(p): Query<PkenParams>) -> ApiResult<Json<Vec<PkenDto>>> {
    let (lot_id, s, e, target) = pken_inputs(&p)?;
    let sql = pken_lot_map_sql(lot_id, present(&p.wf_id), &s, &e);
    Ok(Json(pken_rows(&state.db.query(target, &sql.text, &sql.params, None).await?)))
}

/// GET /api/pken/wflist — Pken WF リスト。
pub async fn pken_wf_list(State(state): State<AppState>, Query(p): Query<PkenParams>) -> ApiResult<Json<Vec<PkenDto>>> {
    let (lot_id, s, e, target) = pken_inputs(&p)?;
    let sql = pken_wf_list_sql(lot_id, &s, &e);
    Ok(Json(pken_rows(&state.db.query(target, &sql.text, &sql.params, None).await?)))
}

// ------------------------------------------------------------ スクラップ

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScrapParams { pub sb_id: Option<String>, pub pd_id: Option<String>, pub s_date: Option<String>, pub e_date: Option<String>, pub pr_flag: Option<String>, pub target: Option<String> }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrapLotDto { sb_id: String, lot_id: String, pd_id: String, entry_time: String, wf_qty: String, chip_qty: String, scrap_qty: String, scrap_code: String, scrap_name: String }

fn scrap_rows(result: &QueryResult) -> Vec<ScrapLotDto> {
    result.rows.iter().map(|r| ScrapLotDto { sb_id: t(r, 0), lot_id: t(r, 1), pd_id: t(r, 2), entry_time: t(r, 3), wf_qty: t(r, 4), chip_qty: t(r, 5), scrap_qty: t(r, 6), scrap_code: t(r, 7), scrap_name: t(r, 8) }).collect()
}

/// フロー区分。prFlag が "1"（既定）なら製品 PR/ES、それ以外は PR/ES 以外。
fn push_flow_class(sql: &mut Sql, pr_flag: &Option<String>) {
    sql.push(if present(pr_flag).unwrap_or("1") == "1" { " AND B.FLOW_CLASS IN ('PR','ES')" } else { " AND B.FLOW_CLASS NOT IN ('PR','ES')" });
}

/// ScrapDao.selectInventoryLotList 相当（SB_ID は 3A0 固定）。
pub fn scrap_list_sql(pd_id: Option<&str>, s_date: &str, e_date: &str, pr_flag: &Option<String>) -> Sql {
    let mut sql = Sql::oracle("SELECT B.SB_ID, B.LOT_ID, B.PD_ID, TO_CHAR(A.CREATE_TIME,'YYYY/MM/DD HH24:MI:SS'), A.WF_QUANTITY, A.CHIP_QUANTITY, '' AS SCRAP_QTY, 'N/A' AS SCRAP_CODE, '' AS SCRAP_NAME \
FROM INVENTORY_LOT A JOIN LOT B ON B.SB_ID = A.SB_ID AND B.LOT_ID = A.LOT_ID \
WHERE A.SB_ID = '3A0' AND A.CURRENT_STATUS = '01' AND A.INVENTORY_CLASS = '09' AND A.PRODUCT_TYPE = '01'");
    sql.push(" AND A.CREATE_TIME >= TO_DATE(").bind(s_date).push(DATE_FORMAT);
    sql.push(" AND A.CREATE_TIME < TO_DATE(").bind(e_date).push(DATE_FORMAT);
    push_flow_class(&mut sql, pr_flag);
    if let Some(pd) = pd_id { sql.push(" AND B.PD_ID LIKE ").bind(pd).push(" || '%'"); }
    sql.push(" ORDER BY A.CREATE_TIME, A.LOT_ID");
    sql
}

/// ScrapDao.selectInventoryLotScrapListForChipHist 相当。
pub fn scrap_chip_sql(sb_id: &str, pd_id: Option<&str>, s_date: &str, e_date: &str, pr_flag: &Option<String>) -> Sql {
    let mut sql = Sql::oracle("SELECT AA.SB_ID, AA.LOT_ID, AA.PD_ID, TO_CHAR(AA.CREATE_TIME,'YYYY/MM/DD HH24:MI:SS'), '' AS WF_QTY, '' AS CHIP_QTY, TO_CHAR(COUNT(BB.ITEM_ID)), BB.ITEM_ID, '' AS SCRAP_NAME \
FROM (SELECT B.SB_ID, B.LOT_ID, B.PD_ID, A.CREATE_TIME, C.CHIP_ID, C.LOT_EVENT_ID, MAX(C.ENTRY_TIME) AS ENTRY_TIME \
FROM INVENTORY_LOT A JOIN LOT B ON B.SB_ID = A.SB_ID AND B.LOT_ID = A.LOT_ID \
JOIN CHIP_HISTORY C ON C.SB_ID = A.SB_ID AND C.LOT_ID = A.LOT_ID WHERE A.SB_ID = ");
    sql.bind(sb_id).push(" AND A.CURRENT_STATUS = '01' AND A.INVENTORY_CLASS = '09' AND A.PRODUCT_TYPE = '01'");
    sql.push(" AND A.CREATE_TIME >= TO_DATE(").bind(s_date).push(DATE_FORMAT);
    sql.push(" AND A.CREATE_TIME < TO_DATE(").bind(e_date).push(DATE_FORMAT);
    push_flow_class(&mut sql, pr_flag);
    if let Some(pd) = pd_id { sql.push(" AND B.PD_ID LIKE ").bind(pd).push(" || '%'"); }
    sql.push(" GROUP BY B.SB_ID, B.LOT_ID, B.PD_ID, A.CREATE_TIME, C.CHIP_ID, C.LOT_EVENT_ID) AA \
JOIN CHIP_HISTORY BB ON BB.SB_ID = AA.SB_ID AND BB.LOT_ID = AA.LOT_ID AND BB.CHIP_ID = AA.CHIP_ID AND BB.ENTRY_TIME = AA.ENTRY_TIME \
AND BB.ITEM_ID IN ('0TE1','0TE2','0TZ0') GROUP BY AA.SB_ID, AA.LOT_ID, AA.PD_ID, AA.CREATE_TIME, BB.ITEM_ID ORDER BY AA.CREATE_TIME, AA.LOT_ID");
    sql
}

/// GET /api/scrap — スクラップロット一覧（基本）。
pub async fn scrap_list(State(state): State<AppState>, Query(p): Query<ScrapParams>) -> ApiResult<Json<Vec<ScrapLotDto>>> {
    let (s, e) = scrap_period(&p)?;
    let target = oracle_target(&p.target)?;
    let sql = scrap_list_sql(present(&p.pd_id), &s, &e, &p.pr_flag);
    Ok(Json(scrap_rows(&state.db.query(target, &sql.text, &sql.params, None).await?)))
}

/// GET /api/scrap/chip — スクラップロット一覧（Chip 履歴付き、異物スクラップ項目別）。
pub async fn scrap_chip(State(state): State<AppState>, Query(p): Query<ScrapParams>) -> ApiResult<Json<Vec<ScrapLotDto>>> {
    let sb_id = present(&p.sb_id).ok_or_else(|| ApiError::bad_request("sbId / sDate / eDate は必須です。"))?;
    let (s, e) = scrap_period(&p)?;
    let target = oracle_target(&p.target)?;
    let sql = scrap_chip_sql(sb_id, present(&p.pd_id), &s, &e, &p.pr_flag);
    Ok(Json(scrap_rows(&state.db.query(target, &sql.text, &sql.params, None).await?)))
}

fn scrap_period(p: &ScrapParams) -> ApiResult<(String, String)> {
    if present(&p.s_date).is_none() || present(&p.e_date).is_none() { return Err(ApiError::bad_request("sDate と eDate は必須です。(例: 2025/01/01 00:00:00)")); }
    let start = required_datetime(&p.s_date, "sDate")?;
    let end = optional_end_exclusive(&p.e_date, "eDate")?.expect("終了日は検証済み");
    if start >= end { return Err(ApiError::bad_request("終了日時は開始日時以降にしてください。")); }
    Ok((start, end))
}

// ------------------------------------------------------------ タイムチャート

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TimeChartParams { pub line_id: Option<String>, pub sb_id: Option<String>, pub pd_id: Option<String>, pub flow_type: Option<String>, pub target: Option<String> }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdTimeChartDto { sb_id: String, pd_id: String, op_id: String, op_rpt: String, x_factor: String, product_last_day: String }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LotStatusExtDto { sb_id: String, lot_id: String, op_id: String, step_id: String, wf_quantity: String, lot_stop_flag: String, lot_hold_flag: String, lot_priority: String, grb_class: String }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpWorkEndDto { lot_id: String, op_id: String, work_end_time: String }

fn sb_and_pd(p: &TimeChartParams) -> ApiResult<(&str, &str)> {
    match (present(&p.sb_id), present(&p.pd_id)) { (Some(s), Some(d)) => Ok((s, d)), _ => Err(ApiError::bad_request("sbId と pdId は必須です。")) }
}

/// フロータイプ P は製品（PR, ES）、それ以外は試作（ZZ, WS, TS）。
fn flow_condition(flow_type: &Option<String>) -> &'static str {
    if present(flow_type).unwrap_or("P").eq_ignore_ascii_case("P") { " AND a.FLOW_CLASS IN ('PR','ES')" } else { " AND a.FLOW_CLASS IN ('ZZ','WS','TS')" }
}

/// GET /api/timechart — PD タイムチャート（PCDT の MySQL）。
pub async fn pd_time_chart(State(state): State<AppState>, Query(p): Query<TimeChartParams>) -> ApiResult<Json<Vec<PdTimeChartDto>>> {
    let (sb_id, pd_id) = sb_and_pd(&p)?;
    let line_id = present(&p.line_id).ok_or_else(|| ApiError::bad_request("lineId は必須です。"))?;
    let mut sql = Sql::mysql("SELECT a.sb_id, a.pd_id, a.op_id, b.op_raw_process_time_hour, b.x_factor, b.product_last_day \
FROM pd_traveler_plus a LEFT JOIN pd_time_chart b ON b.line_id = a.line_id AND b.sb_id = a.sb_id AND b.pd_id = a.pd_id AND b.op_id = a.op_id WHERE a.line_id = ");
    sql.bind(line_id).push(" AND a.sb_id = ").bind(sb_id).push(" AND a.pd_id = ").bind(pd_id);
    sql.push(" GROUP BY a.sb_id, a.pd_id, a.op_id, b.op_raw_process_time_hour, b.x_factor, b.product_last_day ORDER BY MIN(a.step_num)");
    let result = state.db.query(DbTarget::Pcdt, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| PdTimeChartDto { sb_id: t(r, 0), pd_id: t(r, 1), op_id: t(r, 2), op_rpt: t(r, 3), x_factor: t(r, 4), product_last_day: t(r, 5) }).collect()))
}

/// GET /api/timechart/lotstatus — 仕掛中ロットのステータス一覧。
pub async fn lot_status_list(State(state): State<AppState>, Query(p): Query<TimeChartParams>) -> ApiResult<Json<Vec<LotStatusExtDto>>> {
    let (sb_id, pd_id) = sb_and_pd(&p)?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT b.sb_id, b.lot_id, b.op_id, b.step_id, b.wf_quantity, b.lot_stop_flag, b.lot_hold_flag, b.lot_priority, a.grb_class \
FROM lot a JOIN lot_status b ON b.SB_ID = a.SB_ID AND b.LOT_ID = a.LOT_ID WHERE a.SB_ID = ");
    sql.bind(sb_id).push(" AND a.PD_ID = ").bind(pd_id).push(flow_condition(&p.flow_type));
    sql.push(" AND a.LOT_FLOW_TYPE IS NULL AND b.SB_OUT_FLAG = 0 ORDER BY b.lot_id");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| LotStatusExtDto { sb_id: t(r, 0), lot_id: t(r, 1), op_id: t(r, 2), step_id: t(r, 3), wf_quantity: t(r, 4), lot_stop_flag: t(r, 5), lot_hold_flag: t(r, 6), lot_priority: t(r, 7), grb_class: t(r, 8) }).collect()))
}

/// GET /api/timechart/workend — 仕掛中ロットの OP 別作業終了時刻。
pub async fn op_work_end(State(state): State<AppState>, Query(p): Query<TimeChartParams>) -> ApiResult<Json<Vec<OpWorkEndDto>>> {
    let (sb_id, pd_id) = sb_and_pd(&p)?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT c.lot_id, c.op_id, TO_CHAR(MAX(c.ENTRY_TIME),'YYYY/MM/DD HH24:MI:SS') \
FROM lot a JOIN lot_status b ON b.SB_ID = a.SB_ID AND b.LOT_ID = a.LOT_ID JOIN lot_event_history c ON c.SB_ID = b.SB_ID AND c.LOT_ID = b.LOT_ID WHERE a.SB_ID = ");
    sql.bind(sb_id).push(" AND a.PD_ID = ").bind(pd_id).push(flow_condition(&p.flow_type));
    sql.push(" AND a.LOT_FLOW_TYPE IS NULL AND b.SB_OUT_FLAG = 0 AND c.LOT_EVENT_ID = 6 GROUP BY c.SB_ID, c.LOT_ID, c.OP_ID ORDER BY c.SB_ID, c.LOT_ID, MAX(c.ENTRY_TIME)");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| OpWorkEndDto { lot_id: t(r, 0), op_id: t(r, 1), work_end_time: t(r, 2) }).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pken_sql_binds_period_lot_and_wafer() {
        let (s, e) = (Some("2025/01/01 00:00:00".to_owned()), Some("2025/01/31 00:00:00".to_owned()));
        let sql = pken_lot_map_sql("AB'C", Some("01"), &s, &e);
        // 期間は外側と chip_history の両方に入る。
        assert_eq!(sql.params, vec!["2025/01/01 00:00:00", "2025/01/31 00:00:00", "AB'C", "01", "2025/01/01 00:00:00", "2025/01/31 00:00:00"]);
        assert!(sql.text.contains("a.entry_time >= TO_DATE(:p1, 'YYYY/MM/DD HH24:MI:SS')"));
        assert!(sql.text.contains("a.entry_time < TO_DATE(:p2, 'YYYY/MM/DD HH24:MI:SS')"));
        assert!(sql.text.contains("b.wf_id = :p4"));
        assert!(!sql.text.contains("AB'C"));
        let sql = pken_wf_list_sql("L", &None, &None);
        assert_eq!(sql.params, vec!["L"]);
    }

    #[test]
    fn scrap_sql_uses_flow_class_and_optional_pd() {
        let sql = scrap_list_sql(None, "2025/01/01 00:00:00", "2025/01/31 00:00:00", &Some("0".into()));
        assert!(sql.text.contains("NOT IN ('PR','ES')"));
        assert_eq!(sql.params.len(), 2);
        let sql = scrap_chip_sql("3A0", Some("PD"), "2025/01/01 00:00:00", "2025/01/31 00:00:00", &None);
        assert!(sql.text.contains("B.FLOW_CLASS IN ('PR','ES')"));
        assert_eq!(sql.params, vec!["3A0", "2025/01/01 00:00:00", "2025/01/31 00:00:00", "PD"]);
    }

    #[test]
    fn flow_type_selects_product_or_trial() {
        assert!(flow_condition(&None).contains("'PR','ES'"));
        assert!(flow_condition(&Some("p".into())).contains("'PR','ES'"));
        assert!(flow_condition(&Some("T".into())).contains("'ZZ','WS','TS'"));
    }
}
