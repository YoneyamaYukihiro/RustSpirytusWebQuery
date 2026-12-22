//! Java 版 `/SWQ` の読み取り系インターフェース。
use std::collections::HashMap;
use axum::{extract::{Query, State}, Form, response::{Html, IntoResponse, Response}};
use crate::{AppState, db::{DbTarget, QueryResult}, general::{escape_html, validate_select}, inquiry, map, web::{ApiError, ApiResult}};
use serde_json::Value;

type Params = HashMap<String, String>;

fn arg<'a>(p: &'a Params, name: &str) -> Option<&'a str> { p.get(name).map(|v| v.trim()).filter(|v| !v.is_empty()) }
fn required<'a>(p: &'a Params, name: &str) -> ApiResult<&'a str> { arg(p, name).ok_or_else(|| ApiError::bad_request(format!("{name} は必須です。"))) }
fn target(p: &Params) -> ApiResult<DbTarget> {
    match required(p, "schema")?.to_ascii_lowercase().as_str() {
        "swq" => Ok(DbTarget::Swq), "trn01" => Ok(DbTarget::Spirytus), "trn01d" => Ok(DbTarget::SpirytusDeve), "trn01t" => Ok(DbTarget::SpirytusPat),
        _ => Err(ApiError::bad_request("schema は swq / trn01 / trn01d / trn01t を指定してください。")),
    }
}
fn text(value: &Value, key: &str) -> String { value.get(key).and_then(Value::as_str).unwrap_or("").to_owned() }
fn result(columns: Vec<String>, rows: Vec<Vec<String>>) -> QueryResult {
    QueryResult { columns, rows: rows.into_iter().map(|row| row.into_iter().map(Some).collect()).collect(), truncated: false }
}
fn render(result: &QueryResult) -> String {
    let mut html = String::from("<html><head><meta charset='utf-8'><title>SpirytusWebQuery</title></head><body><form id='f1' name='formBean' method='post' action='/SWQ'><table border='1' rules='all'><tr bgcolor='lightgreen'><th nowrap>No.</th>");
    for column in &result.columns { html.push_str(&format!("<th nowrap>{}</th>", escape_html(column))); }
    html.push_str("</tr>");
    for (i, row) in result.rows.iter().enumerate() {
        html.push_str(&format!("<tr><td align='right' nowrap>{}</td>", i + 1));
        for value in row { html.push_str(&format!("<td nowrap>{}</td>", escape_html(value.as_deref().filter(|v| !v.is_empty()).unwrap_or("　")))); }
        html.push_str("</tr>");
    }
    html.push_str("</table></form></body></html>"); html
}
fn query_params(p: &Params) -> inquiry::TimeChartParams {
    inquiry::TimeChartParams { line_id: Some("H1".into()), sb_id: arg(p,"sbid").map(str::to_owned), pd_id: arg(p,"pdid").map(str::to_owned), flow_type: arg(p,"flowtype").map(str::to_owned), target: arg(p,"schema").map(str::to_owned) }
}
fn values<T: serde::Serialize>(value: T) -> Vec<Value> { serde_json::to_value(value).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default() }

async fn execute(state: AppState, p: Params) -> ApiResult<QueryResult> {
    let db = target(&p)?;
    if let Some(sql) = arg(&p, "sql") {
        let sql = validate_select(sql).map_err(ApiError::bad_request)?;
        let r = state.db.query(db, &sql, &[], Some(state.max_rows)).await?;
        if r.truncated { return Err(ApiError::bad_request("検索結果が上限を超えました。検索条件を絞ってください。")); }
        return Ok(r);
    }
    match required(&p, "procedure")? {
        "MasterWpList" => Ok(state.db.query(DbTarget::Swq, "SELECT * FROM spirytus.m_wp ORDER BY sb_id, wp_id", &[], None).await?),
        "AppUse" => Ok(state.db.query(DbTarget::Swq, "SELECT * FROM swq.define WHERE key1 = ? AND key2 = 'USE_FLAG' AND key3 = 1", &[required(&p,"appno")?.into()], None).await?),
        "ChipSummary" | "ChipSummarySimple" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let sql = "SELECT NVL(scrap_item_id, 'good'), chip_status, COUNT(chip_status) FROM chip WHERE sb_id = :p1 AND wf_id = :p2 GROUP BY scrap_item_id, chip_status ORDER BY scrap_item_id, chip_status";
            let data = state.db.query(db, sql, &[required(&p,"sbid")?.into(),required(&p,"wfid")?.into()], None).await?;
            let mut groups: std::collections::BTreeMap<String, [u64; 3]> = std::collections::BTreeMap::new();
            let (mut good, mut bad) = (0u64,0u64);
            for row in &data.rows {
                let item = QueryResult::text(row,0); let status = QueryResult::text(row,1);
                let count = QueryResult::text(row,2).parse::<u64>().unwrap_or(0);
                let index = match status.as_str() { "3" => 1, "5" => 2, _ => 0 };
                groups.entry(item).or_default()[index] = count;
                match status.as_str() { "1" | "5" => good += count, "2" | "3" => bad += count, _ => {} }
            }
            if arg(&p,"procedure") == Some("ChipSummarySimple") {
                Ok(result(vec!["良".into(),"不良".into(),"合計".into()], vec![vec![good.to_string(),bad.to_string(),(good+bad).to_string()]]))
            } else {
                let mut totals = [0u64;3];
                let mut rows = Vec::new();
                for (item,counts) in groups { if item == "good" { continue; } for i in 0..3 { totals[i] += counts[i]; } rows.push(vec![item,counts[0].to_string(),counts[1].to_string(),counts[2].to_string()]); }
                rows.push(vec!["合計".into(),totals[0].to_string(),totals[1].to_string(),totals[2].to_string()]);
                Ok(result(vec!["ID".into(),"不良".into(),"払出".into(),"傾向".into()],rows))
            }
        },
        "MasterRecipeList" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let wp = required(&p,"wpid")?.to_owned();
            let associations = state.db.query(db, "SELECT DISTINCT B.SB_ID, B.WP_ID, B.RECIPE_ID, C.PD_ID, D.PD_VERSION FROM m_wp A, m_condition$recipe B, m_pd_traveler_detail C, m_pd_traveler D, (SELECT sb_id, pd_id, MAX(pd_version) AS pd_version FROM m_pd WHERE stat_id = 'APPLY' GROUP BY sb_id, pd_id) E WHERE A.wp_id = :p1 AND B.SB_ID = A.SB_ID AND B.WP_ID = A.WP_ID AND C.SB_ID = B.SB_ID AND C.CONDITION_ID = B.CONDITION_ID AND C.CONDITION_VERSION = B.CONDITION_VERSION AND D.SB_ID = C.SB_ID AND D.PD_ID = C.PD_ID AND D.ENTRY_ID = C.ENTRY_ID AND E.SB_ID = D.SB_ID AND E.PD_ID = D.PD_ID AND E.PD_VERSION = D.PD_VERSION ORDER BY pd_id, recipe_id", &[wp.clone()], None).await?;
            let mut mapping: HashMap<String,Vec<String>> = HashMap::new();
            for row in &associations.rows { mapping.entry(QueryResult::text(row,2)).or_default().push(QueryResult::text(row,3)); }
            let mut recipes = state.db.query(db, "SELECT A.WP_NAME, B.WP_ID, B.RECIPE_ID, B.STAT_ID, B.COMMENTS, B.CATEGORY_ID, B.DEFAULT_FLAG, B.RECIPE_BODY_FLAG, B.EDIT_TIME, B.EDIT_EMP_ID, B.COLLECT_TYPE_NUM, B.FB_KIND, B.VA_CONDITION_ID, B.NG_GROUP_ID, B.VA_CONDITION_FLAG, B.CHAMBER_AUTO_SELECT_FLAG, B.ACCELE_FACTER, B.FR_TIME_LOW, B.FR_TIME_HIGH, B.FR_TIME_PRISM_HIGH, C.* FROM m_wp A, m_recipe B, m_recipe_body C WHERE A.WP_ID = :p1 AND B.SB_ID = A.SB_ID AND B.WP_ID = A.WP_ID AND C.SB_ID (+) = B.SB_ID AND C.RECIPE_BODY_ID (+) = B.RECIPE_BODY_ID", &[wp], None).await?;
            recipes.columns.push("PD_ID".into());
            for row in &mut recipes.rows { row.push(Some(mapping.get(&QueryResult::text(row,2)).map(|v| v.join(",")).unwrap_or_default())); }
            Ok(recipes)
        },
        "ProductLotList" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let sql = "SELECT A.SB_ID, A.LOT_ID, A.PD_ID, A.FLOW_CLASS, B.WF_QUANTITY, B.LOT_PRIORITY, B.LOT_STOP_FLAG, B.LOT_HOLD_FLAG, TRN_UTIL.GETSTATUSNAME('110', B.CURRENT_STATUS) CURRENT_STATUS_NAME, B.OP_ID, B.STEP_ID, TRN_UTIL.GETCURPOSNAME(C.CURRENT_POSITION_ID) CURRENT_POSITION_NAME, TRN_UTIL.SELECTWPNAME(B.WP_ID) WP_NAME, A.THROWIN_DATE, A.PLAN_FINISH_DATE, A.PLAN_SHIP_DATE FROM LOT A, LOT_STATUS B, CARRIER C WHERE A.SB_ID = '1A0' AND B.SB_ID = A.SB_ID AND B.LOT_ID = A.LOT_ID AND B.SB_OUT_FLAG = 0 AND C.CARRIER_ID = B.CARRIER_ID ORDER BY B.LOT_HOLD_FLAG, B.LOT_PRIORITY DESC, B.CURRENT_STATUS, A.LOT_ID";
            Ok(state.db.query(db, sql, &[], None).await?)
        },
        "ObanHistory" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let sql = "SELECT aa.PD_ID, aa.LOT_ID, bb.WF_ID, (bb.CHIP_QUANTITY - bb.CHIP_OUT_QUANTITY - bb.CHIP_FORWARD_QUANTITY), aa.SB_OUT_FLAG, aa.OP_ID, aa.STEP_ID, aa.CARRIER_ID, aa.CURRENT_POSITION, aa.OBAN_TIME, bb.CHIP_QUANTITY FROM (SELECT * FROM (SELECT a.SB_ID, b.PD_ID, a.LOT_ID, c.OP_ID, c.STEP_ID, c.SB_OUT_FLAG, c.CARRIER_ID, TRN_UTIL.GETCURPOSNAME(d.CURRENT_POSITION_ID) AS CURRENT_POSITION, TO_CHAR(a.ENTRY_TIME,'YYYY/MM/DD HH24:MI:SS') AS OBAN_TIME FROM WP_EVENT_HISTORY a, LOT b, LOT_STATUS c, CARRIER d WHERE a.WP_ID = :p1 AND a.EVENT_ID = 5 AND b.SB_ID = a.SB_ID AND b.LOT_ID = a.LOT_ID AND b.FLOW_CLASS IN ('PR','ES') AND c.SB_ID = b.SB_ID AND c.LOT_ID = b.LOT_ID AND d.CARRIER_ID = c.CARRIER_ID ORDER BY a.ENTRY_TIME DESC, b.LOT_ID) WHERE ROWNUM <= 50) aa, WAFER bb WHERE bb.SB_ID = aa.SB_ID AND bb.LOT_ID = aa.LOT_ID";
            let mut data = state.db.query(db, sql, &[required(&p,"wpid")?.into()], None).await?;
            data.columns = ["機種", "ロットID", "WFID", "良品Chip数", "流動外", "大工程", "小工程", "キャリアID", "キャリア位置", "貼り合せ日時", "Chip数"].iter().map(ToString::to_string).collect();
            Ok(data)
        },
        "PdTraveler" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let sql = "SELECT DISTINCT A.SB_ID, A.PD_ID, A.STEP_NUM, A.OP_ID, A.STEP_ID, D.RECIPE_ID, D.WP_ID, E.WP_NAME, SYSDATE ENTRY_TIME FROM M_PD_TRAVELER_DETAIL A, (SELECT * FROM (SELECT X.SB_ID, X.PD_ID, X.PD_VERSION, X.ENTRY_ID FROM M_PD_TRAVELER X, M_WORKING_SET Y WHERE X.SB_ID = :p1 AND X.PD_ID = :p2 AND Y.ENTRY_ID = X.ENTRY_ID AND Y.STAT_ID = 'APPLY' ORDER BY PD_VERSION DESC, ENTRY_ID DESC) WHERE ROWNUM = 1) B, M_CONDITION$RECIPE D, M_WP E WHERE A.SB_ID = B.SB_ID AND A.PD_ID = B.PD_ID AND A.ENTRY_ID = B.ENTRY_ID AND D.SB_ID = A.SB_ID AND D.CONDITION_ID = A.CONDITION_ID AND D.CONDITION_VERSION = A.CONDITION_VERSION AND D.DEFAULT_FLAG = '1' AND E.WP_ID = D.WP_ID ORDER BY PD_ID, STEP_NUM, WP_ID";
            Ok(state.db.query(db, sql, &[required(&p,"sbId")?.into(),required(&p,"pdId")?.into()], None).await?)
        },
        "WpEventHistory" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let start = crate::web::normalize_datetime(required(&p,"sDate")?).ok_or_else(|| ApiError::bad_request("sDate の日時形式が不正です。"))?;
            let end = crate::web::normalize_datetime(required(&p,"eDate")?).ok_or_else(|| ApiError::bad_request("eDate の日時形式が不正です。"))?;
            let sql = "SELECT B.LOT_EVENT_NAME, TO_CHAR(A.ENTRY_TIME,'YYYY/MM/DD HH24:MI:SS') AS ENTRY_TIME, A.LOT_ID, A.RECIPE_ID, A.MES_MODE_ID, CASE A.MC_STATUS WHEN '0' THEN '待機中' WHEN '3' THEN '処理実行中' ELSE TO_CHAR(A.MC_STATUS) END AS MC_STATUS, A.USE_NAME, A.OLD_USE_NAME, A.USE_CHAMBER, A.EMP_NAME FROM WP_EVENT_HISTORY A JOIN M_LOT_EVENT B ON B.LOT_EVENT_ID = A.EVENT_ID WHERE A.WP_ID = :p1 AND A.ENTRY_TIME >= TO_DATE(:p2,'YYYY/MM/DD HH24:MI:SS') AND A.ENTRY_TIME < TO_DATE(:p3,'YYYY/MM/DD HH24:MI:SS') ORDER BY A.ENTRY_TIME";
            Ok(state.db.query(db, sql, &[required(&p,"wpId")?.into(),start,end], None).await?)
        },
        "MapInfo" => {
            let size = required(&p,"size")?.to_owned();
            let rows = state.db.query(DbTarget::Swq, "SELECT start_column, chip_count FROM spirytus.m_map_info WHERE map_kind = 0 AND screen_size_id = ? ORDER BY row_num", &[size], None).await?;
            let reverse = arg(&p,"reverse") == Some("on");
            map_info(&rows, reverse)
        },
        "LotTimeChart" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let a = values(inquiry::pd_time_chart(State(state.clone()), Query(query_params(&p))).await?.0);
            let b = values(inquiry::lot_status_list(State(state.clone()), Query(query_params(&p))).await?.0);
            let c = values(inquiry::op_work_end(State(state), Query(query_params(&p))).await?.0);
            Ok(time_chart(&a,&b,&c))
        },
        "LotStatus" => {
            if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
            let rows = values(inquiry::lot_status_list(State(state), Query(query_params(&p))).await?.0);
            let cols = ["ロット", "大工程", "小工程", "優先度", "保留", "停止", "WF", "GRB"];
            let keys = ["lotId", "opId", "stepId", "lotPriority", "lotHoldFlag", "lotStopFlag", "wfQuantity", "grbClass"];
            Ok(result(cols.iter().map(ToString::to_string).collect(), rows.iter().map(|r| keys.iter().map(|k| text(r,k)).collect()).collect()))
        },
        "GaikanInspection" => {
            let data = map::gaikan(State(state), Query(map::MapParams { target: arg(&p,"schema").map(str::to_owned), ..Default::default() })).await?.0;
            let columns = data.first().and_then(Value::as_object).map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
            let rows = data.iter().map(|row| columns.iter().map(|key| text(row,key)).collect()).collect();
            Ok(result(columns,rows))
        },
        other => Err(ApiError::bad_request(format!("procedure {other} はまだ移植されていません。"))),
    }
}

fn time_chart(pd: &[Value], lots: &[Value], work: &[Value]) -> QueryResult {
    let mut columns: Vec<String> = ["機種", "大工程", "実加工時間", "X-Factor", "LeadTime"].iter().map(ToString::to_string).collect();
    columns.extend(lots.iter().map(|r| text(r,"lotId")));
    let rows = pd.iter().map(|p| {
        let mut row: Vec<String> = ["pdId", "opId", "opRpt", "xFactor", "productLastDay"].iter().map(|k| text(p,k)).collect();
        row.extend(lots.iter().map(|lot| work.iter().find(|w| text(w,"lotId") == text(lot,"lotId") && text(w,"opId") == text(p,"opId")).map(|w| text(w,"workEndTime")).unwrap_or_default())); row
    }).collect();
    result(columns,rows)
}

fn map_info(layout: &QueryResult, reverse: bool) -> ApiResult<QueryResult> {
    let mut serial: usize = 0;
    let mut rows = Vec::new();
    for row in &layout.rows {
        let start = QueryResult::text(row,0).parse::<usize>().map_err(|_| ApiError::bad_request("不正なマップ開始列です。"))?;
        let count = QueryResult::text(row,1).parse::<usize>().map_err(|_| ApiError::bad_request("不正なマップチップ数です。"))?;
        if start == 0 || start > 10000 || count > 10000 { return Err(ApiError::bad_request("不正なマップレイアウトです。")); }
        let mut out = vec!["-".to_string(); start - 1];
        for i in 0..count { let n = if reverse { serial + count - i } else { serial + i + 1 }; out.push(format!("{n:03}")); }
        serial += count; out.extend(vec!["-".to_string(); start - 1]); rows.push(out);
    }
    let width = rows.first().map(Vec::len).unwrap_or(0);
    let columns = (1..=width).map(|n| if reverse { (width+1-n).to_string() } else { n.to_string() }).collect();
    Ok(result(columns,rows))
}

async fn wf_map(state: &AppState, p: &Params) -> ApiResult<String> {
    let db = target(p)?;
    if !db.is_oracle() { return Err(ApiError::bad_request("この処理には trn01 / trn01d / trn01t を指定してください。")); }
    let size = state.db.query(DbTarget::Swq, "SELECT screen_size_id FROM spirytus.m_pd WHERE pd_id = ?", &[required(p,"pdid")?.into()], None).await?;
    let screen = size.rows.last().map(|r| QueryResult::text(r,0)).filter(|v| !v.is_empty()).ok_or_else(|| ApiError::not_found("機種のスクリーンサイズが見つかりません。"))?;
    let layout = state.db.query(DbTarget::Swq, "SELECT start_column, chip_count FROM spirytus.m_map_info WHERE map_kind = 0 AND screen_size_id = ? ORDER BY row_num", &[screen], None).await?;
    let table = map_info(&layout, false)?;
    let chips = state.db.query(db, "SELECT chip_id, chip_status, scrap_item_id FROM chip WHERE sb_id = :p1 AND wf_id = :p2 AND chip_status <> '1' ORDER BY chip_id", &[required(p,"sbid")?.into(),required(p,"wfid")?.into()], None).await?;
    let mut by_id = HashMap::new();
    for row in &chips.rows {
        let full_id = QueryResult::text(row,0);
        let id: String = full_id.chars().rev().take(3).collect::<String>().chars().rev().collect();
        by_id.insert(id, (QueryResult::text(row,1), QueryResult::text(row,2)));
    }
    let simple = arg(p,"procedure") == Some("WfMapSimple");
    let display = arg(p,"disp") == Some("ON");
    let mut html = String::from("<html><head><meta charset='utf-8'><title>SpirytusWebQuery</title></head><body><form id='f1' name='formBean' method='post' action='/SWQ'><table border='1' rules='all'><tr bgcolor='lightgreen'><th nowrap>No.</th>");
    for col in &table.columns { html.push_str(&format!("<th nowrap>{}</th>", escape_html(col))); }
    html.push_str("</tr>");
    for (i,row) in table.rows.iter().enumerate() {
        html.push_str(&format!("<tr><td bgcolor='lightgreen' align='right' nowrap>{}</td>",i+1));
        for cell in row {
            let id = cell.as_deref().unwrap_or("-");
            let (color, value) = if id == "-" { ("dimgray", "-") } else if let Some((status, scrap)) = by_id.get(id) {
                (match status.as_str() { "2" => "lightpink", "3" => "lightgreen", "5" => "yellow", _ => "white" }, if simple { id } else { scrap.as_str() })
            } else { ("white", if display { id } else { "　" }) };
            html.push_str(&format!("<td bgcolor='{color}' nowrap>{}</td>",escape_html(value)));
        }
        html.push_str("</tr>");
    }
    html.push_str("</table></form></body></html>");
    Ok(html)
}

async fn handle(state: AppState, p: Params) -> Response {
    if matches!(arg(&p,"procedure"), Some("WfMap" | "WfMapSimple")) && arg(&p,"sql").is_none() {
        return match wf_map(&state,&p).await { Ok(html) => Html(html).into_response(), Err(e) => (e.0, Html(format!("<html><body>ERROR: {}</body></html>",escape_html(&e.1)))).into_response() };
    }
    match execute(state,p).await { Ok(r) => Html(render(&r)).into_response(), Err(e) => (e.0, Html(format!("<html><body>ERROR: {}</body></html>",escape_html(&e.1)))).into_response() }
}
pub async fn get(State(state): State<AppState>, Query(p): Query<Params>) -> Response { handle(state,p).await }
pub async fn post(State(state): State<AppState>, Query(mut query): Query<Params>, Form(form): Form<Params>) -> Response { query.extend(form); handle(state,query).await }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn legacy_map_reverses_each_row() {
        let layout = result(vec![], vec![vec!["2".into(),"3".into()],vec!["1".into(),"2".into()]]);
        let map = map_info(&layout, true).unwrap();
        assert_eq!(map.columns, vec!["5","4","3","2","1"]);
        assert_eq!(map.rows[0], vec![Some("-".into()),Some("003".into()),Some("002".into()),Some("001".into()),Some("-".into())]);
    }
    #[test] fn legacy_timechart_combines_lots_and_operations() {
        let pd = vec![serde_json::json!({"pdId":"P","opId":"OP","opRpt":"2","xFactor":"1","productLastDay":"3"})];
        let lots = vec![serde_json::json!({"lotId":"L"})];
        let work = vec![serde_json::json!({"lotId":"L","opId":"OP","workEndTime":"T"})];
        let table = time_chart(&pd,&lots,&work);
        assert_eq!(table.columns[5], "L"); assert_eq!(table.rows[0][5].as_deref(),Some("T"));
    }
}
