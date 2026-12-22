//! マップ系（移行元 MapApiController / MapService）。チップマップ、マップレイアウト、
//! 外観検査中ロット、WP 一覧・イベント履歴、ILM 関連の時刻。

use crate::{db::{DbTarget, QueryResult}, web::{dynamic_result, oracle_target, present, required_datetime, rows_as_objects, ApiError, ApiResult, Sql}, AppState};
use axum::{extract::{Query, State}, Json};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn t(row: &[Option<String>], i: usize) -> String { QueryResult::text(row, i) }

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MapParams {
    pub sb_id: Option<String>, pub lot_id: Option<String>, pub wf_id: Option<String>, pub screen_size_id: Option<String>,
    pub pd_id: Option<String>, pub wp_id: Option<String>, pub start_date: Option<String>, pub end_date: Option<String>, pub target: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChipDto { sb_id: String, lot_id: String, wf_id: String, chip_id: String, chip_status: String, scrap_item_id: String }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapLayoutRow { row_num: i64, start_column: i64, chip_count: i64 }

/// Java 版と同様に SWQ の機種マスタからスクリーンサイズを取得する。
pub async fn screen_size(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<serde_json::Value>> {
    let pd = present(&p.pd_id).ok_or_else(|| ApiError::bad_request("pdId は必須です。"))?;
    let mut sql = Sql::mysql("SELECT screen_size_id FROM spirytus.m_pd WHERE pd_id = ");
    sql.bind(pd);
    let result = state.db.query(DbTarget::Swq, &sql.text, &sql.params, None).await?;
    let row = result.rows.last().ok_or_else(|| ApiError::not_found("機種のスクリーンサイズが見つかりません。"))?;
    Ok(Json(serde_json::json!({"screenSizeId": t(row, 0)})))
}

/// GET /api/map/chip — チップステータス一覧。
pub async fn chip(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<Vec<ChipDto>>> {
    let (Some(sb_id), Some(wf_id)) = (present(&p.sb_id), present(&p.wf_id)) else {
        return Err(ApiError::bad_request("sbId / wfId は必須です。"));
    };
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT sb_id, lot_id, wf_id, chip_id, chip_status, scrap_item_id FROM spirytus.chip WHERE sb_id = ");
    sql.bind(sb_id).push(" AND wf_id = ").bind(wf_id);
    if let Some(lot_id) = present(&p.lot_id) { sql.push(" AND lot_id = ").bind(lot_id); }
    sql.push(" ORDER BY chip_id");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| ChipDto { sb_id: t(r, 0), lot_id: t(r, 1), wf_id: t(r, 2), chip_id: t(r, 3), chip_status: t(r, 4), scrap_item_id: t(r, 5) }).collect()))
}

/// 数値列を整数にする。数値でない場合は 0。
fn int(row: &[Option<String>], i: usize) -> i64 { t(row, i).trim().parse::<f64>().map(|v| v as i64).unwrap_or(0) }

/// GET /api/map/layout — m_map_info の行ごとの開始列とチップ数（reverse パラメーターは移行元と同じく未使用）。
pub async fn layout(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<Vec<MapLayoutRow>>> {
    let screen = present(&p.screen_size_id).ok_or_else(|| ApiError::bad_request("screenSizeId は必須です。"))?;
    let target = DbTarget::Swq;
    let mut sql = Sql::mysql("SELECT row_num, start_column, chip_count FROM spirytus.m_map_info WHERE map_kind = 0 AND screen_size_id = ");
    sql.bind(screen).push(" ORDER BY row_num");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(result.rows.iter().map(|r| MapLayoutRow { row_num: int(r, 0), start_column: int(r, 1), chip_count: int(r, 2) }).collect()))
}

/// GET /api/map/gaikan — 外観検査中ロット（SB 2A0、WP H2GINTENKE*）。列名をキーにした配列。
pub async fn gaikan(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<Vec<Value>>> {
    let target = oracle_target(&p.target)?;
    let sql = "SELECT a.sb_id, a.pd_id, a.lot_id, d.wf_id, b.op_id, b.step_id, b.wp_id, c.wp_name, b.current_status, \
(b.chip_quantity - b.chip_out_quantity - b.chip_forward_quantity - b.chip_hold_quantity) AS lot_chip_qty, \
(d.chip_quantity - d.chip_out_quantity - d.chip_forward_quantity) AS wf_chip_qty, c.emp_id, c.emp_name, c.entry_time \
FROM spirytus.lot a JOIN spirytus.lot_status b ON b.sb_id = a.sb_id AND b.lot_id = a.lot_id \
JOIN spirytus.lot_event_history c ON c.sb_id = b.sb_id AND c.lot_id = b.lot_id AND c.step_id = b.step_id AND c.lot_event_id = 4 \
JOIN spirytus.wafer d ON d.sb_id = a.sb_id AND d.lot_id = a.lot_id \
WHERE a.sb_id = '2A0' AND a.flow_class IN ('PR','ES') AND a.cf_flag = 0 AND b.current_status = 2 AND b.wp_id LIKE 'H2GINTENKE%' ORDER BY a.lot_id, d.wf_id";
    let result = state.db.query(target, sql, &[], None).await?;
    Ok(Json(rows_as_objects(&result, "")))
}

/// GET /api/map/wp — WP 一覧（m_wp 全列）。
pub async fn wp_list(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<Value>> {
    let _ = p;
    let result = state.db.query(DbTarget::Swq, "SELECT * FROM spirytus.m_wp ORDER BY sb_id, wp_id", &[], None).await?;
    Ok(Json(dynamic_result(&result)))
}

/// GET /api/map/wp/event — WP イベント履歴（開始日時以上、終了日時未満）。
pub async fn wp_event(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<Value>> {
    let wp_id = present(&p.wp_id).ok_or_else(|| ApiError::bad_request("wpId は必須です。"))?;
    let start = required_datetime(&p.start_date, "startDate")?;
    let end = required_datetime(&p.end_date, "endDate")?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT B.LOT_EVENT_NAME, A.ENTRY_TIME, A.LOT_ID, A.RECIPE_ID, A.MES_MODE_ID, A.MC_STATUS, A.USE_NAME, A.OLD_USE_NAME, A.USE_CHAMBER, A.EMP_NAME \
FROM WP_EVENT_HISTORY A JOIN M_LOT_EVENT B ON B.LOT_EVENT_ID = A.EVENT_ID WHERE A.WP_ID = ");
    sql.bind(wp_id).push(" AND A.ENTRY_TIME >= TO_DATE(").bind(start).push(", 'YYYY/MM/DD HH24:MI:SS') AND A.ENTRY_TIME < TO_DATE(").bind(end).push(", 'YYYY/MM/DD HH24:MI:SS') ORDER BY A.ENTRY_TIME");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(dynamic_result(&result)))
}

/// 1 列目をキー、2 列目を値にした JSON オブジェクト（値が NULL の場合は null）。
fn key_value_map(result: &QueryResult) -> Value {
    let mut map = Map::new();
    for row in &result.rows {
        map.insert(t(row, 0), row.get(1).cloned().flatten().map(Value::String).unwrap_or(Value::Null));
    }
    Value::Object(map)
}

fn wf_param(p: &MapParams) -> ApiResult<&str> { present(&p.wf_id).ok_or_else(|| ApiError::bad_request("wfId は必須です。")) }

/// GET /api/map/ilm/point — 装置種別 19 / 20 の最終作業終了時刻（キーは eq_type）。
pub async fn ilm_point(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<Value>> {
    let wf_id = wf_param(&p)?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT TO_CHAR(C.eq_type), TO_CHAR(MAX(B.entry_time), 'YYYY-MM-DD\"T\"HH24:MI:SS') FROM spirytus.wafer A \
JOIN spirytus.lot_event_history B ON B.lot_id = A.lot_id AND B.sb_id = A.sb_id AND B.lot_event_id = 6 \
JOIN spirytus.m_wp C ON C.wp_id = B.wp_id WHERE A.wf_id = ");
    sql.bind(wf_id).push(" AND C.eq_type IN (19, 20) GROUP BY C.eq_type ORDER BY C.eq_type");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(key_value_map(&result)))
}

/// GET /api/map/ilm/proc — ILM 装置（eq_type 27）の処理時刻（キーは処理順 1, 2, …）。
pub async fn ilm_proc(State(state): State<AppState>, Query(p): Query<MapParams>) -> ApiResult<Json<Value>> {
    let wf_id = wf_param(&p)?;
    let target = oracle_target(&p.target)?;
    let mut sql = Sql::oracle("SELECT TO_CHAR(ROWNUM), entry_time FROM (SELECT TO_CHAR(MAX(B.entry_time), 'YYYY-MM-DD\"T\"HH24:MI:SS') AS entry_time, MAX(B.entry_time) AS sort_time \
FROM spirytus.m_wp A JOIN spirytus.wf_history B ON B.sb_id = A.sb_id AND B.wp_id = A.wp_id WHERE A.eq_type = 27 AND B.lot_event_id = 27 AND B.wf_id = ");
    sql.bind(wf_id).push(" GROUP BY B.wf_id, B.op_id, B.step_id ORDER BY sort_time)");
    let result = state.db.query(target, &sql.text, &sql.params, None).await?;
    Ok(Json(key_value_map(&result)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_value_map_keeps_order_and_nulls() {
        let result = QueryResult { columns: vec!["K".into(), "V".into()], rows: vec![vec![Some("19".into()), Some("2025-01-01T00:00:00".into())], vec![Some("20".into()), None]], truncated: false };
        assert_eq!(key_value_map(&result).to_string(), r#"{"19":"2025-01-01T00:00:00","20":null}"#);
    }

    #[test]
    fn layout_numbers_accept_oracle_number_text() {
        let row = vec![Some("3".into()), Some("12.0".into()), None];
        assert_eq!((int(&row, 0), int(&row, 1), int(&row, 2)), (3, 12, 0));
    }
}
