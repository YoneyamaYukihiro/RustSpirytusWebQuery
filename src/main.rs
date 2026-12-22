//! サーバー起動、ルーティング、アクセスログ。
//! 移行元 SpirytusWebQuery と同じくログインはなく、既定ではローカルホストでのみ待ち受ける。
//! 他の PC（Excel WebQuery など）から使う場合だけ、明示的な設定で指定 IP に公開する。

use axum::{extract::{ConnectInfo, MatchedPath, Request}, http::{header, StatusCode}, middleware::{self, Next}, response::{Html, IntoResponse, Response}, routing::{get, post}, Json, Router};
use serde::Deserialize;
use std::{env, net::SocketAddr, sync::{atomic::{AtomicU64, Ordering}, Arc}, time::{Duration, Instant}};
use tracing::Instrument;
use tracing_subscriber::{filter::filter_fn, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter, Layer};

mod access_log;
mod admin;
mod db;
mod general;
mod inquiry;
mod lot;
mod legacy;
mod map;
mod web;

/// 各ハンドラーで共有する接続先と設定。
#[derive(Clone)]
pub struct AppState { pub db: Arc<db::Databases>, pub max_rows: usize }

#[derive(Clone, Copy)]
struct LogScreen(&'static str);
#[derive(Deserialize)]
struct PageView { page: String }
static REQUEST_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// ログインがないため、LAN での待受は明示設定と個別 IP を必要とする。
fn validate_bind_address(address: SocketAddr, allow_insecure_lan: bool) -> Result<(), &'static str> {
    if address.ip().is_loopback() { return Ok(()); }
    if !allow_insecure_lan { return Err("LAN で利用するには ALLOW_INSECURE_LAN=1 の設定が必要です"); }
    if address.ip().is_unspecified() || address.ip().is_multicast() { return Err("BIND_ADDRESS には公開するネットワークの具体的な IP アドレスを指定してください"); }
    Ok(())
}

/// 画面の URL。いずれも同じ index.html を返し、画面の切替はブラウザー側で行う。
const PAGE_PATHS: [&str; 11] = ["/", "/general", "/swq/lot", "/swq/pken", "/swq/scrap", "/swq/timechart", "/swq/map", "/swq/wfmap", "/swq/ilmmap", "/admin/dbhealth", "/admin/actionhistory"];

pub fn app(state: AppState) -> Router { routes(state).layer(middleware::from_fn(log_access)) }

fn routes(state: AppState) -> Router {
    let mut router = Router::new();
    for path in PAGE_PATHS { router = router.route(path, get(index)); }
    router
        .route("/app.css", get(css)).route("/app.js", get(js)).route("/pages.js", get(pages_js))
        .route("/api/page-view", post(page_view))
        .route("/api/general", get(general::query_json).post(general::query_json_post))
        .route("/api/general/table", get(general::query_table))
        .route("/api/lot", get(lot::list))
        .route("/api/lot/status", get(lot::status))
        .route("/api/lot/history", get(lot::history))
        .route("/api/lot/oban", get(lot::oban))
        .route("/api/master/pd", get(lot::pd_list))
        .route("/api/pken", get(inquiry::pken_lot_map))
        .route("/api/pken/wflist", get(inquiry::pken_wf_list))
        .route("/api/scrap", get(inquiry::scrap_list))
        .route("/api/scrap/chip", get(inquiry::scrap_chip))
        .route("/api/timechart", get(inquiry::pd_time_chart))
        .route("/api/timechart/lotstatus", get(inquiry::lot_status_list))
        .route("/api/timechart/workend", get(inquiry::op_work_end))
        .route("/api/map/chip", get(map::chip))
        .route("/api/map/layout", get(map::layout))
        .route("/api/map/screen-size", get(map::screen_size))
        .route("/SWQ", get(legacy::get).post(legacy::post))
        .route("/api/map/gaikan", get(map::gaikan))
        .route("/api/map/wp", get(map::wp_list))
        .route("/api/map/wp/event", get(map::wp_event))
        .route("/api/map/ilm/point", get(map::ilm_point))
        .route("/api/map/ilm/proc", get(map::ilm_proc))
        .route("/api/admin/db", get(admin::db_list))
        .route("/api/admin/db/{name}/check", get(admin::db_check))
        .route("/api/admin/action-history", get(admin::action_history))
        .with_state(state)
}

#[tokio::main]
/// 設定を読み込み、HTTP サーバーを起動する。DB への接続は初回利用時に行う。
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    let log_dir = env::var("ACCESS_LOG_DIR").unwrap_or_else(|_| "logs".into());
    let log_file_name = env::var("ACCESS_LOG_FILE_NAME").unwrap_or_else(|_| "access.log".into());
    let max_size_mb = access_log::config_value("ACCESS_LOG_MAX_SIZE_MB", 10, false)?;
    let max_files = access_log::config_value("ACCESS_LOG_MAX_FILES", 0, true)?;
    let max_size = max_size_mb.checked_mul(1024 * 1024).ok_or("ACCESS_LOG_MAX_SIZE_MB が大きすぎます")?;
    let access_file = access_log::AccessLogWriter::new(&log_dir, &log_file_name, max_size, max_files)?;
    let (access_writer, _access_guard) = tracing_appender::non_blocking::NonBlockingBuilder::default().lossy(false).finish(access_file);
    let console = tracing_subscriber::fmt::layer()
        .with_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("rust_spirytus_webquery=info")));
    let access_log = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(access_writer)
        .with_filter(filter_fn(|metadata| metadata.is_span() || matches!(metadata.target(), "rust_spirytus_webquery::access" | "rust_spirytus_webquery::lifecycle" | "rust_spirytus_webquery::sql" | "sqlx::query") || (metadata.target().starts_with("rust_spirytus_webquery") && *metadata.level() == tracing::Level::ERROR)));
    tracing_subscriber::registry().with(console).with(access_log).init();

    let timeout = Duration::from_secs(access_log::config_value("DB_TIMEOUT_SECONDS", 15, false)?);
    let max_rows = usize::try_from(access_log::config_value("GENERAL_QUERY_MAX_ROWS", 100_000, false)?)?;
    let address: SocketAddr = env::var("BIND_ADDRESS").unwrap_or_else(|_| "127.0.0.1:5100".into()).parse()?;
    let allow_insecure_lan = env::var("ALLOW_INSECURE_LAN").as_deref() == Ok("1");
    validate_bind_address(address, allow_insecure_lan)?;
    if !address.ip().is_loopback() { tracing::warn!(%address, "ログインなしでネットワークから SQL を実行できる状態です。社内ネットワークに限定し、読み取り専用の DB ユーザーを使用してください"); }
    let databases = db::Databases::from_env(timeout)?;
    for info in databases.infos().iter().filter(|i| !i.configured) { tracing::warn!(db = info.name, "接続先が設定されていません"); }
    let state = AppState { db: Arc::new(databases), max_rows };
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(target: "rust_spirytus_webquery::lifecycle", %address, "サーバーを起動しました");
    let result = axum::serve(listener, app(state).into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await;
    match &result {
        Ok(()) => tracing::info!(target: "rust_spirytus_webquery::lifecycle", "サーバーを停止しました"),
        Err(error) => tracing::error!(target: "rust_spirytus_webquery::lifecycle", %error, "サーバーがエラーにより停止しました"),
    }
    result?;
    Ok(())
}

/// 接続元・画面・ルート・応答・処理時間を記録する。SQL ログとはリクエスト ID で関連付ける。
/// URL のクエリ値（SQL を含む）はアクセスログに記録しない。
async fn log_access(request: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().map(|path| path.as_str().to_owned()).unwrap_or_else(|| "<unmatched>".into());
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip().to_string()).unwrap_or_else(|| "unknown".into());
    let request_id = REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let span = tracing::info_span!("request", request_id);
    let response = next.run(request).instrument(span.clone()).await;
    let screen = response.extensions().get::<LogScreen>().map(|value| value.0).unwrap_or("—");
    let _entered = span.enter();
    tracing::info!(target: "rust_spirytus_webquery::access", client_ip = %peer, screen = ?screen, %method, route = %route, status = response.status().as_u16(), elapsed_ms = start.elapsed().as_millis(), "HTTP access");
    response
}

/// 画面切替を記録する。画面名はサーバー側の許可リストからのみ選ぶ。
async fn page_view(Json(input): Json<PageView>) -> Response {
    let name = match input.page.as_str() {
        "home" => "ホーム",
        "general" => "General クエリ",
        "lot" => "ロット照会",
        "pken" => "不良品照会",
        "scrap" => "スクラップ照会",
        "timechart" => "タイムチャート",
        "map" => "ウェーハマップ",
        "wfmap" => "WF マップ",
        "ilmmap" => "ILM マップ",
        "dbhealth" => "DB 接続確認状況",
        "actionhistory" => "アクション履歴",
        _ => return (StatusCode::BAD_REQUEST, "画面が存在しません").into_response(),
    };
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.extensions_mut().insert(LogScreen(name));
    response
}

async fn index() -> Html<&'static str> { Html(include_str!("../static/index.html")) }
async fn css() -> impl IntoResponse { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("../static/app.css")) }
async fn js() -> impl IntoResponse { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../static/app.js")) }
async fn pages_js() -> impl IntoResponse { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../static/pages.js")) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tower::ServiceExt;

    fn test_state() -> AppState { AppState { db: Arc::new(db::Databases::empty()), max_rows: 10 } }

    async fn call(uri: &str) -> (StatusCode, String) {
        // アクセスログの記録位置を共有しないよう、ログ層なしのルーターで確認する。
        let response = routes(test_state()).oneshot(Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap()).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[test]
    fn bind_address_requires_explicit_lan_opt_in() {
        assert!(validate_bind_address("127.0.0.1:5100".parse().unwrap(), false).is_ok());
        assert!(validate_bind_address("192.168.1.20:5100".parse().unwrap(), false).is_err());
        assert!(validate_bind_address("192.168.1.20:5100".parse().unwrap(), true).is_ok());
        assert!(validate_bind_address("0.0.0.0:5100".parse().unwrap(), true).is_err());
        assert!(validate_bind_address("[::]:5100".parse().unwrap(), true).is_err());
    }

    #[tokio::test]
    async fn pages_and_assets_are_served() {
        for path in PAGE_PATHS { let (status, body) = call(path).await; assert_eq!(status, StatusCode::OK, "{path}"); assert!(body.contains("SpirytusWebQuery")); }
        for path in ["/app.css", "/app.js", "/pages.js"] { assert_eq!(call(path).await.0, StatusCode::OK, "{path}"); }
        assert_eq!(call("/unknown").await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn required_parameters_are_checked_before_db_access() {
        for (uri, message) in [
            ("/api/lot", "sbId は必須です。"),
            ("/api/lot?sbId=2A0", "pdId または lotId を指定してください。"),
            ("/api/lot/status?sbId=2A0", "sbId と lotId は必須です。"),
            ("/api/lot?sbId=2A0&pdId=X&target=general", "target は"),
            ("/api/pken", "lotId は必須です。"),
            ("/api/pken?lotId=A&sDate=2025/02/30", "sDate の日時形式"),
            ("/api/scrap?sDate=2025/01/01", "sDate と eDate は必須です。"),
            ("/api/scrap/chip?sDate=2025/01/01&eDate=2025/01/31", "sbId / sDate / eDate は必須です。"),
            ("/api/timechart?sbId=2A0", "sbId と pdId は必須です。"),
            ("/api/timechart?sbId=2A0&pdId=PD", "lineId は必須です。"),
            ("/api/scrap?sDate=2025/02/01&eDate=2025/01/31", "終了日時は開始日時以降"),
            ("/api/map/chip?sbId=2A0&lotId=L", "sbId / wfId は必須です。"),
            ("/api/map/layout", "screenSizeId は必須です。"),
            ("/api/map/wp/event?wpId=W&startDate=2025/01/01", "endDate は必須です。"),
            ("/api/map/ilm/point", "wfId は必須です。"),
            ("/api/general?sql=DELETE%20FROM%20lot", "SELECT / WITH 文のみ実行できます。"),
            ("/api/general?procedure=P", "procedure の実行には対応していません。"),
        ] {
            let (status, body) = call(uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
            assert!(body.contains(message), "{uri}: {body}");
        }
    }

    #[tokio::test]
    async fn unconfigured_database_returns_json_error() {
        let (status, body) = call("/api/lot?sbId=2A0&pdId=X").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("Spirytus が設定されていません"));
        let (status, body) = call("/api/general/table?schema=general&sql=SELECT%201").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("ERROR: 接続先 General が設定されていません"));
        let (_, body) = call("/api/general/table?sql=DROP%20TABLE%20x").await;
        assert!(body.contains("ERROR: SELECT文を指定してください。"));
        let (status, body) = call("/api/admin/db/Pcdt/check?timeout=3").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"ok\":false"));
    }

    #[tokio::test]
    async fn legacy_get_and_post_route_to_the_expected_database() {
        for (uri, expected) in [
            ("/SWQ?schema=trn01d&sql=SELECT%201%20FROM%20DUAL", "SpirytusDeve"),
            ("/SWQ?schema=trn01t&sql=SELECT%201%20FROM%20DUAL", "SpirytusPat"),
            ("/SWQ?schema=swq&procedure=MapInfo&size=S", "Swq"),
        ] {
            let (status, body) = call(uri).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}: {body}");
            assert!(body.contains(expected), "{uri}: {body}");
        }
        let request = Request::builder().method("POST").uri("/SWQ?schema=swq")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(axum::body::Body::from("procedure=MapInfo&size=S")).unwrap();
        let response = routes(test_state()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let (status, _) = call("/SWQ?schema=bad&sql=SELECT%201").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = call("/api/general?schema=trn01dx&sql=SELECT%201").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn access_log_records_result_without_query_values() {
        use std::io::{self, Write};
        #[derive(Clone)]
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> { self.0.lock().unwrap().extend_from_slice(bytes); Ok(bytes.len()) }
            fn flush(&mut self) -> io::Result<()> { Ok(()) }
        }
        let captured = Arc::new(Mutex::new(Vec::new()));
        let output = captured.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).without_time().with_writer(move || Capture(output.clone())).finish();
        tracing::subscriber::with_default(subscriber, || {
            // 並行する他のテストがログ出力先なしで記録位置の判定を済ませていても、記録されるようにする。
            tracing::callsite::rebuild_interest_cache();
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            runtime.block_on(async {
                let app = app(test_state());
                let mut request = Request::builder().uri("/api/general?schema=general&sql=SELECT%20secret_value").body(axum::body::Body::empty()).unwrap();
                request.extensions_mut().insert(ConnectInfo("192.0.2.8:4321".parse::<SocketAddr>().unwrap()));
                app.clone().oneshot(request).await.unwrap();
                app.clone().oneshot(Request::builder().uri("/private-unknown").body(axum::body::Body::empty()).unwrap()).await.unwrap();
                let response = app.oneshot(Request::builder().method("POST").uri("/api/page-view").header(header::CONTENT_TYPE, "application/json").body(axum::body::Body::from(r#"{"page":"lot"}"#)).unwrap()).await.unwrap();
                assert_eq!(response.status(), StatusCode::NO_CONTENT);
            });
        });
        let log = String::from_utf8(captured.lock().unwrap().clone()).unwrap();
        assert!(log.contains("client_ip=192.0.2.8"));
        assert!(log.contains("route=/api/general"));
        assert!(log.contains("status=503"));
        assert!(log.contains("ロット照会"));
        assert!(log.contains("route=<unmatched>"));
        assert!(!log.contains("private-unknown"));
        // SQL ログは実行した文を記録するが、アクセスログの URL にはクエリ値を残さない。
        assert!(!log.contains("sql=SELECT%20secret_value"));
    }
}
