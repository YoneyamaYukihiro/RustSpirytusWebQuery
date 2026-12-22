//! 接続先 DB（Oracle: Spirytus 本番・開発・PAT / MySQL: General・PCDT）の設定と SQL 実行。
//! 列の型に依存しない汎用クエリのため、結果は列名と文字列（NULL は None）の表として返す。
//! すべての問い合わせは読み取り専用トランザクション内で実行し、終了後にロールバックする。

use futures_util::TryStreamExt;
use serde::Serialize;
use sqlx::{mysql::{MySqlPoolOptions, MySqlRow}, Column, MySqlPool, Row, TypeInfo};
use std::{collections::HashMap, env, sync::{Arc, Mutex}, time::{Duration, Instant}};

/// 接続先 DB。名前は移行元の appsettings.json の接続文字列名に合わせる。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum DbTarget { Spirytus, SpirytusDeve, SpirytusPat, General, Pcdt, Swq }

impl DbTarget {
    pub const ALL: [DbTarget; 6] = [DbTarget::Spirytus, DbTarget::SpirytusDeve, DbTarget::SpirytusPat, DbTarget::General, DbTarget::Pcdt, DbTarget::Swq];

    /// 未知の名前を本番に振り分けず、呼び出し元でエラーにする。
    pub fn from_schema(schema: &str) -> Option<DbTarget> {
        Some(match schema.trim().to_ascii_lowercase().as_str() {
            "general" => DbTarget::General,
            "pcdt" => DbTarget::Pcdt,
            "swq" => DbTarget::Swq,
            "spirytus_deve" | "trn01d" => DbTarget::SpirytusDeve,
            "spirytus_pat" | "trn01t" => DbTarget::SpirytusPat,
            "spirytus" | "trn01" => DbTarget::Spirytus,
            _ => return None,
        })
    }
    /// 照会画面の `target` パラメーター。照会 SQL は Oracle 用のため Spirytus 系のみ受け付ける。
    pub fn from_oracle_param(value: Option<&str>) -> Option<DbTarget> {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") | Some("spirytus") | Some("trn01") => Some(DbTarget::Spirytus),
            Some("spirytus_deve") | Some("trn01d") => Some(DbTarget::SpirytusDeve),
            Some("spirytus_pat") | Some("trn01t") => Some(DbTarget::SpirytusPat),
            _ => None,
        }
    }
    pub fn from_key(key: &str) -> Option<DbTarget> { DbTarget::ALL.into_iter().find(|t| t.key().eq_ignore_ascii_case(key)) }
    pub fn key(self) -> &'static str {
        match self { DbTarget::Spirytus => "Spirytus", DbTarget::SpirytusDeve => "SpirytusDeve", DbTarget::SpirytusPat => "SpirytusPat", DbTarget::General => "General", DbTarget::Pcdt => "Pcdt", DbTarget::Swq => "Swq" }
    }
    pub fn is_oracle(self) -> bool { matches!(self, DbTarget::Spirytus | DbTarget::SpirytusDeve | DbTarget::SpirytusPat) }
    fn env_prefix(self) -> &'static str {
        match self { DbTarget::Spirytus => "SPIRYTUS", DbTarget::SpirytusDeve => "SPIRYTUS_DEVE", DbTarget::SpirytusPat => "SPIRYTUS_PAT", DbTarget::General => "GENERAL", DbTarget::Pcdt => "PCDT", DbTarget::Swq => "SWQ" }
    }
}

/// 列名と行データ。値は表示用の文字列で、NULL は None。
#[derive(Debug, Default, Clone, PartialEq)]
pub struct QueryResult { pub columns: Vec<String>, pub rows: Vec<Vec<Option<String>>>, pub truncated: bool }

impl QueryResult {
    /// 列番号の値を返す。NULL や範囲外は空文字。
    pub fn text(row: &[Option<String>], index: usize) -> String { row.get(index).cloned().flatten().unwrap_or_default() }
}

#[derive(Debug)]
pub enum DbError { NotConfigured(DbTarget), Timeout(DbTarget), Limit(usize), Driver(String) }

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::NotConfigured(t) => write!(f, "接続先 {} が設定されていません（.env を確認してください）", t.key()),
            DbError::Timeout(t) => write!(f, "接続先 {} の処理がタイムアウトしました", t.key()),
            DbError::Limit(max) => write!(f, "検索結果が上限 {max} 件を超えました。検索条件を絞ってください。"),
            DbError::Driver(message) => f.write_str(message),
        }
    }
}

/// 画面表示用の接続先情報。パスワードは含めない。
#[derive(Serialize, Clone)]
pub struct DbInfo { pub name: &'static str, pub db_type: &'static str, pub data_source: String, pub db_user: String, pub configured: bool }

struct OracleConfig { user: String, password: String, connect: String, pool: Mutex<Option<Arc<oracle::pool::Pool>>> }
type SharedOracle = Arc<OracleConfig>;

pub struct Databases {
    oracle: HashMap<DbTarget, SharedOracle>,
    mysql: HashMap<DbTarget, MySqlPool>,
    infos: Vec<DbInfo>,
    pub timeout: Duration,
    query_max_rows: usize,
}

fn env_value(name: &str) -> Option<String> { env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) }

impl Databases {
    /// 環境変数から接続設定を読み込む。接続は初回利用時に行うため、DB が停止していても起動できる。
    pub fn from_env(timeout: Duration) -> Result<Databases, String> {
        let mut oracle = HashMap::new();
        let mut mysql = HashMap::new();
        let mut infos = Vec::new();
        for target in DbTarget::ALL {
            let prefix = target.env_prefix();
            if target.is_oracle() {
                let user = env_value(&format!("{prefix}_USER"));
                let connect = env_value(&format!("{prefix}_CONNECT"));
                let password = env::var(format!("{prefix}_PASSWORD")).unwrap_or_default();
                infos.push(DbInfo { name: target.key(), db_type: "Oracle", data_source: connect.clone().unwrap_or_default(), db_user: user.clone().unwrap_or_default(), configured: user.is_some() && connect.is_some() });
                if let (Some(user), Some(connect)) = (user, connect) {
                    oracle.insert(target, Arc::new(OracleConfig { user, password, connect, pool: Mutex::new(None) }));
                }
            } else {
                let url = env_value(&format!("{prefix}_DATABASE_URL"));
                let (data_source, db_user) = url.as_deref().map(describe_mysql_url).unwrap_or_default();
                infos.push(DbInfo { name: target.key(), db_type: "MySQL", data_source, db_user, configured: url.is_some() });
                if let Some(url) = url {
                    let pool = MySqlPoolOptions::new().max_connections(5).acquire_timeout(timeout).connect_lazy(&url)
                        .map_err(|e| format!("{prefix}_DATABASE_URL を解釈できません: {e}"))?;
                    mysql.insert(target, pool);
                }
            }
        }
        let query_max_rows = usize::try_from(crate::access_log::config_value("QUERY_MAX_ROWS", 100_000, false).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        Ok(Databases { oracle, mysql, infos, timeout, query_max_rows })
    }

    #[cfg(test)]
    pub fn empty() -> Databases {
        Databases { oracle: HashMap::new(), mysql: HashMap::new(), infos: Vec::new(), timeout: Duration::from_secs(1), query_max_rows: 100_000 }
    }

    pub fn infos(&self) -> &[DbInfo] { &self.infos }

    /// SQL を実行する。パラメーターは文字列としてバインドする（Oracle は :p1, :p2 …、MySQL は ?）。
    /// `max_rows` を超える行は読み捨て、`truncated` を立てる。
    /// 実行は所有データのみを持つ `'static` な Future で行う（ハンドラーの Send 判定を安定させるため）。
    pub fn query(&self, target: DbTarget, sql: &str, params: &[String], max_rows: Option<usize>) -> BoxFuture<Result<QueryResult, DbError>> {
        let (sql, params, timeout) = (sql.to_owned(), params.to_vec(), self.timeout);
        let fail_on_limit = max_rows.is_none();
        let limit = max_rows.unwrap_or(self.query_max_rows);
        let oracle = self.oracle.get(&target).cloned();
        let mysql = self.mysql.get(&target).cloned();
        Box::pin(async move {
            let started = Instant::now();
            let result = if target.is_oracle() {
                match oracle { Some(config) => query_oracle(config, target, sql.clone(), params, Some(limit), timeout).await, None => Err(DbError::NotConfigured(target)) }
            } else {
                match mysql { Some(pool) => query_mysql(pool, target, sql.clone(), params, Some(limit), timeout).await, None => Err(DbError::NotConfigured(target)) }
            };
            let result = match result { Ok(r) if fail_on_limit && r.truncated => Err(DbError::Limit(limit)), other => other };
            match &result {
                Ok(r) => tracing::info!(target: "rust_spirytus_webquery::sql", db = target.key(), rows = r.rows.len(), elapsed_ms = started.elapsed().as_millis(), sql = %compact_sql(&sql), "SQL 実行"),
                Err(e) => tracing::error!(target: "rust_spirytus_webquery::sql", db = target.key(), elapsed_ms = started.elapsed().as_millis(), sql = %compact_sql(&sql), error = %e, "SQL 実行に失敗しました"),
            }
            result
        })
    }

    /// 接続確認。Oracle は `SELECT 1 FROM DUAL`、MySQL は `SELECT 1` を実行する。
    pub async fn ping(&self, target: DbTarget, timeout: Duration) -> Result<(), DbError> {
        let sql = if target.is_oracle() { "SELECT 1 FROM DUAL" } else { "SELECT 1" };
        match tokio::time::timeout(timeout, self.query(target, sql, &[], Some(1))).await {
            Ok(result) => result.map(|_| ()),
            Err(_) => Err(DbError::Timeout(target)),
        }
    }
}

pub type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'static>>;

async fn query_mysql(pool: MySqlPool, target: DbTarget, sql: String, params: Vec<String>, max_rows: Option<usize>, timeout: Duration) -> Result<QueryResult, DbError> {
    // 呼び出し元がキャンセルされても、このタスクがタイムアウト後に接続を破棄する。
    let work = tokio::spawn(async move {
        let started = Instant::now();
        let mut conn = tokio::time::timeout(timeout, pool.acquire()).await.map_err(|_| DbError::Timeout(target))?.map_err(driver_error)?;
        let remaining = timeout.saturating_sub(started.elapsed());
        match tokio::time::timeout(remaining, run_mysql(&mut conn, &sql, &params, max_rows)).await {
            Ok(result) => result,
            Err(_) => { conn.close_on_drop(); Err(DbError::Timeout(target)) }
        }
    });
    work.await.map_err(|e| DbError::Driver(e.to_string()))?
}

async fn query_oracle(config: SharedOracle, target: DbTarget, sql: String, params: Vec<String>, max_rows: Option<usize>, timeout: Duration) -> Result<QueryResult, DbError> {
    // Oracle のドライバーはブロッキング処理のため、専用スレッドで実行する。
    let work = tokio::task::spawn_blocking(move || {
        let pool = config.pool(timeout)?;
        run_oracle(&pool, &sql, &params, max_rows, timeout)
    });
    // 応答が戻らない場合でも、画面には一定時間でエラーを返す。
    match tokio::time::timeout(timeout + Duration::from_secs(5), work).await {
        Ok(joined) => joined.map_err(|e| DbError::Driver(e.to_string()))?,
        Err(_) => Err(DbError::Timeout(target)),
    }
}

impl OracleConfig {
    /// 接続プールを返す。作成に失敗した場合は保持せず、次回の要求で再試行する。
    fn pool(&self, timeout: Duration) -> Result<Arc<oracle::pool::Pool>, DbError> {
        let mut slot = self.pool.lock().map_err(|_| DbError::Driver("接続プールの状態が不正です".into()))?;
        if let Some(pool) = slot.as_ref() { return Ok(pool.clone()); }
        let pool = oracle::pool::PoolBuilder::new(self.user.clone(), self.password.clone(), self.connect.clone())
            .min_connections(0).max_connections(5).get_mode(oracle::pool::GetMode::TimedWait(timeout))
            .build().map_err(|e| DbError::Driver(e.to_string()))?;
        let pool = Arc::new(pool);
        *slot = Some(pool.clone());
        Ok(pool)
    }
}

fn run_oracle(pool: &oracle::pool::Pool, sql: &str, params: &[String], max_rows: Option<usize>, timeout: Duration) -> Result<QueryResult, DbError> {
    let err = |e: oracle::Error| DbError::Driver(e.to_string());
    let conn = pool.get().map_err(err)?;
    conn.set_call_timeout(Some(timeout)).map_err(err)?;
    conn.execute("SET TRANSACTION READ ONLY", &[]).map_err(err)?;
    let binds: Vec<&dyn oracle::sql_type::ToSql> = params.iter().map(|p| p as &dyn oracle::sql_type::ToSql).collect();
    let outcome = (|| {
        let rows = conn.query(sql, &binds).map_err(err)?;
        let mut result = QueryResult { columns: rows.column_info().iter().map(|c| c.name().to_owned()).collect(), ..Default::default() };
        for row in rows {
            let row = row.map_err(err)?;
            if max_rows.is_some_and(|max| result.rows.len() >= max) { result.truncated = true; break; }
            result.rows.push(row.sql_values().iter().map(oracle_value).collect());
        }
        Ok(result)
    })();
    let _ = conn.rollback();
    let _ = conn.set_call_timeout(None);
    outcome
}

/// 読み取り専用トランザクションで実行し、終了後は成否にかかわらずロールバックする。
/// 戻り値を Box にするのは、sqlx の Executor の寿命推論エラーを避けるため。
fn run_mysql<'c>(conn: &'c mut sqlx::MySqlConnection, sql: &'c str, params: &'c [String], max_rows: Option<usize>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<QueryResult, DbError>> + Send + 'c>> {
    Box::pin(async move {
        sqlx::Executor::execute(&mut *conn, "START TRANSACTION READ ONLY").await.map_err(driver_error)?;
        let outcome = async {
            let mut query = sqlx::query(sql);
            for p in params { query = query.bind(p); }
            let mut result = QueryResult::default();
            let mut stream = query.fetch(&mut *conn);
            while let Some(row) = stream.try_next().await.map_err(driver_error)? {
                if result.columns.is_empty() { result.columns = row.columns().iter().map(|c| c.name().to_owned()).collect(); }
                if max_rows.is_some_and(|max| result.rows.len() >= max) { result.truncated = true; break; }
                result.rows.push((0..row.columns().len()).map(|i| mysql_value(&row, i)).collect());
            }
            Ok(result)
        }.await;
        let _ = sqlx::Executor::execute(&mut *conn, "ROLLBACK").await;
        outcome
    })
}

fn driver_error(e: sqlx::Error) -> DbError { DbError::Driver(e.to_string()) }

/// ログ用に SQL の改行と連続空白を詰める。バインド値は含まない。
pub fn compact_sql(sql: &str) -> String { sql.split_whitespace().collect::<Vec<_>>().join(" ") }

fn format_datetime(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, nanos: u32) -> String {
    let mut text = format!("{y:04}/{mo:02}/{d:02} {h:02}:{mi:02}:{s:02}");
    if nanos > 0 { let frac = format!("{nanos:09}"); text.push('.'); text.push_str(frac.trim_end_matches('0')); }
    text
}

/// Oracle の値を表示用文字列にする。DATE / TIMESTAMP は `YYYY/MM/DD HH:MM:SS` 形式。
fn oracle_value(value: &oracle::SqlValue) -> Option<String> {
    use oracle::sql_type::{OracleType, Timestamp};
    if value.is_null().unwrap_or(true) { return None; }
    match value.oracle_type() {
        Ok(OracleType::Date | OracleType::Timestamp(_) | OracleType::TimestampTZ(_) | OracleType::TimestampLTZ(_)) => value.get::<Timestamp>().ok()
            .map(|t| format_datetime(t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second(), t.nanosecond())),
        Ok(OracleType::BLOB | OracleType::BFILE | OracleType::LongRaw) => Some("(バイナリ)".into()),
        _ => Some(value.get::<String>().unwrap_or_else(|_| "(表示できない値)".into())),
    }
}

/// MySQL の値を表示用文字列にする。列の型に応じて復号する。
fn mysql_value(row: &MySqlRow, i: usize) -> Option<String> {
    let type_name = row.columns()[i].type_info().name().to_ascii_uppercase();
    macro_rules! try_type { ($t:ty, $f:expr) => { if let Ok(v) = row.try_get::<Option<$t>, _>(i) { return v.map($f); } }; }
    match type_name.as_str() {
        "DATE" => try_type!(time::Date, |d: time::Date| format!("{:04}/{:02}/{:02}", d.year(), u8::from(d.month()), d.day())),
        "DATETIME" | "TIMESTAMP" => {
            try_type!(time::PrimitiveDateTime, |t: time::PrimitiveDateTime| format_datetime(t.year(), u8::from(t.month()) as u32, t.day() as u32, t.hour() as u32, t.minute() as u32, t.second() as u32, t.nanosecond()));
            try_type!(time::OffsetDateTime, |t: time::OffsetDateTime| format_datetime(t.year(), u8::from(t.month()) as u32, t.day() as u32, t.hour() as u32, t.minute() as u32, t.second() as u32, t.nanosecond()));
        }
        "TIME" => try_type!(time::Time, |t: time::Time| format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())),
        _ => {}
    }
    try_type!(String, |v| v);
    try_type!(i64, |v: i64| v.to_string());
    try_type!(u64, |v: u64| v.to_string());
    try_type!(rust_decimal::Decimal, |v: rust_decimal::Decimal| v.to_string());
    try_type!(f64, |v: f64| v.to_string());
    try_type!(f32, |v: f32| v.to_string());
    try_type!(bool, |v: bool| if v { "1".into() } else { "0".into() });
    try_type!(Vec<u8>, |v: Vec<u8>| String::from_utf8_lossy(&v).into_owned());
    Some("(表示できない値)".into())
}

/// MySQL URL からホスト・DB 名とユーザー名を取り出す（パスワードは返さない）。
fn describe_mysql_url(url: &str) -> (String, String) {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let (auth, location) = rest.rsplit_once('@').unwrap_or(("", rest));
    let user = auth.split(':').next().unwrap_or("").to_owned();
    let location = location.split('?').next().unwrap_or("");
    let (host, database) = location.split_once('/').unwrap_or((location, ""));
    (if database.is_empty() { host.to_owned() } else { format!("{host} / {database}") }, user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_names_follow_original_mapping() {
        assert_eq!(DbTarget::from_schema("GENERAL"), Some(DbTarget::General));
        assert_eq!(DbTarget::from_schema("pcdt"), Some(DbTarget::Pcdt));
        assert_eq!(DbTarget::from_schema("spirytus_pat"), Some(DbTarget::SpirytusPat));
        assert_eq!(DbTarget::from_schema("trn01d"), Some(DbTarget::SpirytusDeve));
        assert_eq!(DbTarget::from_schema("trn01t"), Some(DbTarget::SpirytusPat));
        assert_eq!(DbTarget::from_schema("swq"), Some(DbTarget::Swq));
        assert_eq!(DbTarget::from_schema("unknown"), None);
        assert_eq!(DbTarget::from_oracle_param(None), Some(DbTarget::Spirytus));
        assert_eq!(DbTarget::from_oracle_param(Some("spirytus_deve")), Some(DbTarget::SpirytusDeve));
        assert_eq!(DbTarget::from_oracle_param(Some("general")), None);
        assert_eq!(DbTarget::from_key("pcdt"), Some(DbTarget::Pcdt));
    }

    #[test]
    fn mysql_url_description_hides_password() {
        let (source, user) = describe_mysql_url("mysql://swq:secret@cts7202:3306/general?ssl-mode=disabled");
        assert_eq!(source, "cts7202:3306 / general");
        assert_eq!(user, "swq");
        assert!(!source.contains("secret"));
    }

    #[test]
    fn datetime_format_trims_fraction() {
        assert_eq!(format_datetime(2025, 1, 2, 3, 4, 5, 0), "2025/01/02 03:04:05");
        assert_eq!(format_datetime(2025, 1, 2, 3, 4, 5, 120_000_000), "2025/01/02 03:04:05.12");
    }

    #[tokio::test]
    async fn unconfigured_target_is_reported() {
        let db = Databases::empty();
        assert!(matches!(db.query(DbTarget::General, "SELECT 1", &[], None).await, Err(DbError::NotConfigured(DbTarget::General))));
        assert!(matches!(db.query(DbTarget::Spirytus, "SELECT 1 FROM DUAL", &[], None).await, Err(DbError::NotConfigured(DbTarget::Spirytus))));
    }
}
