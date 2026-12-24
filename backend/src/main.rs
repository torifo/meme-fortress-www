use std::{
    collections::HashMap,
    env,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, Query, Request, State},
    http::{Method, StatusCode, header::RETRY_AFTER},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{
    Row, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use tower_http::{
    cors::{Any, CorsLayer},
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use uuid::Uuid;

const DEFAULT_VOTES_CSV_URL: &str = "https://docs.google.com/spreadsheets/d/e/2PACX-1vRFCg0pB6rskTpyNYwgswvxJbRgcTkCYtsIIQCodZxvINGuCGkRW_MkOf5eOSx2yktiLtnGZboi5R4-/pub?output=csv";

// 投票のシートには誰でも行を足せるので、読む量と待つ時間に上限を置く
const SHEET_MAX_BYTES: usize = 10 * 1024 * 1024;
const SHEET_TIMEOUT: Duration = Duration::from_secs(15);
/// 取り込んだばかりのときは、シートへ取りに行かない
const SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// 接続元ごとの、1 分あたりの呼び出しの上限。ふつうに遊ぶと 1 分に 20 回ほど
const CALLS_PER_MINUTE: u32 = 120;
/// つかんだ記録と削った記録は、それぞれ新しいほうからこの数だけ残す
const RECORDS_KEPT: i64 = 100_000;

#[derive(Clone)]
struct AppState {
    db: SqlitePool,
    sheet_url: Arc<str>,
    /// 前に取り込めた時刻。取り込みは 1 つずつにする
    last_sync: Arc<tokio::sync::Mutex<Option<Instant>>>,
    /// 数え始めた時刻と、接続元ごとの呼び出しの数
    calls: Arc<Mutex<(Instant, HashMap<String, u32>)>>,
}

impl AppState {
    fn new(db: SqlitePool, sheet_url: String) -> Self {
        Self {
            db,
            sheet_url: sheet_url.into(),
            last_sync: Arc::default(),
            calls: Arc::new(Mutex::new((Instant::now(), HashMap::new()))),
        }
    }
}

#[derive(Debug, Deserialize)]
struct SeedFile {
    meta: SeedMeta,
    memes: Vec<SeedMeme>,
}

#[derive(Debug, Deserialize)]
struct SeedMeta {
    collected_at: Option<String>,
    total: Option<i64>,
}

#[derive(Debug, Deserialize, Serialize)]
struct SeedMeme {
    id: String,
    name: String,
    name_en: Option<String>,
    description: String,
    origin: Option<String>,
    year: Option<i64>,
    era: Option<String>,
    platform: Option<Vec<String>>,
    context: Option<String>,
    visual_features: Option<String>,
    tags: Option<Vec<String>>,
    region: Option<String>,
    format: Option<Vec<String>>,
    source: Option<String>,
    nsfw: Option<bool>,
}

#[derive(Debug, Serialize)]
struct Meme {
    id: String,
    name: String,
    name_en: Option<String>,
    description: String,
    origin: Option<String>,
    year: Option<i64>,
    era: Option<String>,
    platform: Vec<String>,
    context: Option<String>,
    visual_features: Option<String>,
    tags: Vec<String>,
    region: Option<String>,
    format: Vec<String>,
    source: Option<String>,
    nsfw: bool,
}

#[derive(Debug, Deserialize)]
struct MemeQuery {
    limit: Option<i64>,
    exclude_seen: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct SnatchRequest {
    meme_id: String,
    timing_score: f64,
}

#[derive(Debug, Serialize)]
struct SnatchResponse {
    snatch_id: String,
    postcard_code: String,
    meme: Meme,
}

#[derive(Debug, Deserialize)]
struct RevealRequest {
    snatch_id: String,
    revealed_ratio: f64,
}

#[derive(Debug, Serialize)]
struct RevealResponse {
    reveal_id: String,
    meme: Meme,
    revealed_ratio: f64,
    message: String,
}

#[derive(Debug, Serialize)]
struct CollectionMeme {
    id: String,
    name: String,
    name_en: Option<String>,
    description: String,
    origin: Option<String>,
    year: Option<i64>,
    era: Option<String>,
    platform: Vec<String>,
    context: Option<String>,
    tags: Vec<String>,
    nsfw: bool,
    collect_count: i64,
    last_collected_at: String,
}

#[derive(Debug, Serialize)]
struct RankingMeme {
    id: String,
    name: String,
    era: Option<String>,
    collect_count: i64,
    skip_count: i64,
    total_votes: i64,
    collect_ratio: f64,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    ok: bool,
    meme_count: i64,
}

#[derive(Debug, Serialize)]
struct VoteSyncResponse {
    fetched_rows: usize,
    inserted_rows: u64,
    total_rows: i64,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let db = open_database().await?;
    migrate(&db).await?;
    seed_memes(&db).await?;

    let sheet_url =
        env::var("SHEET_VOTES_CSV_URL").unwrap_or_else(|_| DEFAULT_VOTES_CSV_URL.to_string());

    // 起動時に Google Sheets の vote_logs を非同期で同期（失敗しても続行）
    if let Err(err) = sync_votes_from_sheet(&db, &sheet_url).await {
        tracing::warn!("startup vote sync failed (non-fatal): {err}");
    }

    let app = app(AppState::new(db, sheet_url));

    let port = env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(8787);
    let host: [u8; 4] = env::var("BIND_HOST")
        .ok()
        .and_then(|value| {
            let parts: Vec<u8> = value.split('.').filter_map(|p| p.parse().ok()).collect();
            if parts.len() == 4 {
                Some([parts[0], parts[1], parts[2], parts[3]])
            } else {
                None
            }
        })
        .unwrap_or([0, 0, 0, 0]);
    let addr = SocketAddr::from((host, port));
    let listener = tokio::net::TcpListener::bind(addr).await?;

    tracing::info!("meme fortress backend listening on http://{addr}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    Ok(())
}

fn app(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/memes", get(list_memes))
        .route("/collection", get(list_collection))
        .route("/ranking", get(list_ranking))
        .route("/snatches", post(create_snatch))
        .route("/reveals", post(create_reveal))
        .route("/votes/sync", post(sync_votes))
        .layer(DefaultBodyLimit::max(1024))
        .layer(middleware::from_fn_with_state(state.clone(), limit_calls));

    let frontend_dir = workspace_path("frontend/dist");
    let spa_service =
        ServeDir::new(&frontend_dir).fallback(ServeFile::new(frontend_dir.join("index.html")));

    Router::new()
        .nest("/api", api)
        .fallback_service(spa_service)
        .layer(
            CorsLayer::new()
                .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
                .allow_origin(Any)
                .allow_headers(Any),
        )
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

async fn limit_calls(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    // X-Real-IP は前に立つ nginx-proxy が本当の接続元で上書きする。X-Forwarded-For の先頭は相手が偽れるので見ない
    let from = request
        .headers()
        .get("x-real-ip")
        .and_then(|value| value.to_str().ok())
        .map_or_else(|| peer.ip().to_string(), str::to_owned);
    let count = {
        let mut calls = state.calls.lock().unwrap();
        if calls.0.elapsed() >= Duration::from_secs(60) {
            *calls = (Instant::now(), HashMap::new());
        }
        let count = calls.1.entry(from).or_default();
        *count += 1;
        *count
    };
    if count > CALLS_PER_MINUTE {
        let error = AppError {
            status: StatusCode::TOO_MANY_REQUESTS,
            message: "too many requests".to_string(),
        };
        return ([(RETRY_AFTER, "60")], error).into_response();
    }
    next.run(request).await
}

async fn open_database() -> Result<SqlitePool> {
    let data_dir = workspace_path("data");
    tokio::fs::create_dir_all(&data_dir).await?;
    let db_path = data_dir.join("meme-fortress.sqlite");

    SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(db_options().filename(&db_path))
        .await
        .with_context(|| format!("failed to open {}", db_path.display()))
}

fn db_options() -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .create_if_missing(true)
        // つかんだ記録を消すたびに、それを指す削った記録を全部から探さないように。
        // 指す先があることは、記録を入れる前に確かめている
        .foreign_keys(false)
        // 古い記録を消しても増え続けたときの、最後の止め。ディスクを使い切る前に、256MB（4KB × 65536）で書き込みだけを止める
        .pragma("max_page_count", "65536")
}

async fn migrate(db: &SqlitePool) -> Result<()> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS memes (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          name_en TEXT,
          description TEXT NOT NULL,
          origin TEXT,
          year INTEGER,
          era TEXT,
          platform_json TEXT NOT NULL,
          context TEXT,
          visual_features TEXT,
          tags_json TEXT NOT NULL,
          region TEXT,
          format_json TEXT NOT NULL,
          source TEXT,
          nsfw INTEGER NOT NULL DEFAULT 0,
          seed_collected_at TEXT,
          updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(db)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS snatches (
          id TEXT PRIMARY KEY,
          meme_id TEXT NOT NULL,
          source_area TEXT NOT NULL,
          timing_score REAL NOT NULL,
          postcard_code TEXT NOT NULL,
          created_at TEXT NOT NULL,
          opened_at TEXT,
          FOREIGN KEY (meme_id) REFERENCES memes(id)
        );
        "#,
    )
    .execute(db)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS reveals (
          id TEXT PRIMARY KEY,
          snatch_id TEXT NOT NULL,
          meme_id TEXT NOT NULL,
          revealed_ratio REAL NOT NULL,
          created_at TEXT NOT NULL,
          FOREIGN KEY (snatch_id) REFERENCES snatches(id),
          FOREIGN KEY (meme_id) REFERENCES memes(id)
        );
        "#,
    )
    .execute(db)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS vote_logs (
          id TEXT PRIMARY KEY,
          voted_at TEXT NOT NULL,
          meme_id TEXT NOT NULL,
          action TEXT NOT NULL,
          meme_name TEXT NOT NULL,
          era TEXT NOT NULL,
          source_url TEXT NOT NULL,
          imported_at TEXT NOT NULL,
          UNIQUE (voted_at, meme_id, action, meme_name, era)
        );
        "#,
    )
    .execute(db)
    .await?;

    drop_old_records(db).await?;
    Ok(())
}

async fn seed_memes(db: &SqlitePool) -> Result<()> {
    let seed_path = workspace_path("docs/memes_seed.json");
    let raw = tokio::fs::read_to_string(&seed_path)
        .await
        .with_context(|| format!("failed to read {}", seed_path.display()))?;
    let seed: SeedFile = serde_json::from_str(&raw)?;
    let now = Utc::now().to_rfc3339();

    for meme in seed.memes {
        sqlx::query(
            r#"
            INSERT INTO memes (
              id, name, name_en, description, origin, year, era, platform_json,
              context, visual_features, tags_json, region, format_json, source,
              nsfw, seed_collected_at, updated_at
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
              name = excluded.name,
              name_en = excluded.name_en,
              description = excluded.description,
              origin = excluded.origin,
              year = excluded.year,
              era = excluded.era,
              platform_json = excluded.platform_json,
              context = excluded.context,
              visual_features = excluded.visual_features,
              tags_json = excluded.tags_json,
              region = excluded.region,
              format_json = excluded.format_json,
              source = excluded.source,
              nsfw = excluded.nsfw,
              seed_collected_at = excluded.seed_collected_at,
              updated_at = excluded.updated_at;
            "#,
        )
        .bind(meme.id)
        .bind(meme.name)
        .bind(meme.name_en)
        .bind(meme.description)
        .bind(meme.origin)
        .bind(meme.year)
        .bind(meme.era)
        .bind(serde_json::to_string(&meme.platform.unwrap_or_default())?)
        .bind(meme.context)
        .bind(meme.visual_features)
        .bind(serde_json::to_string(&meme.tags.unwrap_or_default())?)
        .bind(meme.region)
        .bind(serde_json::to_string(&meme.format.unwrap_or_default())?)
        .bind(meme.source)
        .bind(i64::from(meme.nsfw.unwrap_or(false)))
        .bind(seed.meta.collected_at.clone())
        .bind(&now)
        .execute(db)
        .await?;
    }

    if let Some(total) = seed.meta.total {
        tracing::info!("seeded memes from docs/memes_seed.json; declared total={total}");
    }

    Ok(())
}

async fn list_collection(
    State(state): State<AppState>,
) -> Result<Json<Vec<CollectionMeme>>, AppError> {
    let rows = sqlx::query(
        r#"
        SELECT
            m.id, m.name, m.name_en, m.description, m.origin, m.year, m.era,
            m.platform_json, m.context, m.tags_json, m.nsfw,
            COUNT(vl.id) as collect_count,
            MAX(vl.voted_at) as last_collected_at
        FROM memes m
        JOIN vote_logs vl ON vl.meme_id = m.id AND vl.action = 'collect'
        GROUP BY m.id
        ORDER BY collect_count DESC, m.name
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    let items = rows
        .into_iter()
        .map(|row| CollectionMeme {
            id: row.get("id"),
            name: row.get("name"),
            name_en: row.get("name_en"),
            description: row.get("description"),
            origin: row.get("origin"),
            year: row.get("year"),
            era: row.get("era"),
            platform: parse_json_array(row.get("platform_json")),
            context: row.get("context"),
            tags: parse_json_array(row.get("tags_json")),
            nsfw: row.get::<i64, _>("nsfw") != 0,
            collect_count: row.get("collect_count"),
            last_collected_at: row.get("last_collected_at"),
        })
        .collect();

    Ok(Json(items))
}

async fn list_ranking(
    State(state): State<AppState>,
) -> Result<Json<Vec<RankingMeme>>, AppError> {
    let rows = sqlx::query(
        r#"
        SELECT
            m.id, m.name, m.era,
            COUNT(CASE WHEN vl.action = 'collect' THEN 1 END) as collect_count,
            COUNT(CASE WHEN vl.action = 'skip' THEN 1 END) as skip_count,
            COUNT(vl.id) as total_votes
        FROM memes m
        LEFT JOIN vote_logs vl ON vl.meme_id = m.id
        GROUP BY m.id
        HAVING total_votes > 0
        ORDER BY collect_count DESC, total_votes DESC
        LIMIT 200
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    let items = rows
        .into_iter()
        .map(|row| {
            let collect: i64 = row.get("collect_count");
            let total: i64 = row.get("total_votes");
            RankingMeme {
                id: row.get("id"),
                name: row.get("name"),
                era: row.get("era"),
                collect_count: collect,
                skip_count: row.get("skip_count"),
                total_votes: total,
                collect_ratio: if total > 0 {
                    collect as f64 / total as f64
                } else {
                    0.0
                },
            }
        })
        .collect();

    Ok(Json(items))
}

async fn health(State(state): State<AppState>) -> Result<Json<HealthResponse>, AppError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memes")
        .fetch_one(&state.db)
        .await?;

    Ok(Json(HealthResponse {
        ok: true,
        meme_count: count,
    }))
}

async fn list_memes(
    State(state): State<AppState>,
    Query(query): Query<MemeQuery>,
) -> Result<Json<Vec<Meme>>, AppError> {
    let limit = query.limit.unwrap_or(96).clamp(1, 500);
    let exclude_seen = query.exclude_seen.unwrap_or(false);

    let rows = if exclude_seen {
        sqlx::query(
            r#"
            SELECT m.* FROM memes m
            WHERE m.id NOT IN (SELECT DISTINCT meme_id FROM vote_logs)
            ORDER BY RANDOM()
            LIMIT ?
            "#,
        )
        .bind(limit)
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query("SELECT * FROM memes ORDER BY RANDOM() LIMIT ?")
            .bind(limit)
            .fetch_all(&state.db)
            .await?
    };

    Ok(Json(rows.into_iter().map(row_to_meme).collect()))
}

/// 記録は誰でも足せるので、DB を埋めないよう古いものから消す。rowid は足した順に増える。
/// 票（vote_logs）は数えるのに要るので消さない
async fn drop_old_records(db: &SqlitePool) -> sqlx::Result<()> {
    for sql in [
        "DELETE FROM reveals WHERE rowid <= (SELECT MAX(rowid) FROM reveals) - ?",
        "DELETE FROM snatches WHERE rowid <= (SELECT MAX(rowid) FROM snatches) - ?",
    ] {
        sqlx::query(sql).bind(RECORDS_KEPT).execute(db).await?;
    }
    Ok(())
}

async fn create_snatch(
    State(state): State<AppState>,
    Json(payload): Json<SnatchRequest>,
) -> Result<Json<SnatchResponse>, AppError> {
    drop_old_records(&state.db).await?;
    let meme = find_meme(&state.db, &payload.meme_id).await?;
    let source_area = meme.platform.first().map_or("架空SNS", String::as_str);
    let snatch_id = Uuid::new_v4().to_string();
    let postcard_code = format!("MF-{}", &snatch_id[..8].to_uppercase());
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        r#"
        INSERT INTO snatches (id, meme_id, source_area, timing_score, postcard_code, created_at)
        VALUES (?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(&snatch_id)
    .bind(&payload.meme_id)
    .bind(source_area)
    .bind(payload.timing_score.clamp(0.0, 1.0))
    .bind(&postcard_code)
    .bind(now)
    .execute(&state.db)
    .await?;

    Ok(Json(SnatchResponse {
        snatch_id,
        postcard_code,
        meme,
    }))
}

async fn create_reveal(
    State(state): State<AppState>,
    Json(payload): Json<RevealRequest>,
) -> Result<Json<RevealResponse>, AppError> {
    drop_old_records(&state.db).await?;
    let row = sqlx::query("SELECT meme_id FROM snatches WHERE id = ?")
        .bind(&payload.snatch_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("snatch not found"))?;
    let meme_id: String = row.get("meme_id");
    let meme = find_meme(&state.db, &meme_id).await?;
    let reveal_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let ratio = payload.revealed_ratio.clamp(0.0, 1.0);

    sqlx::query(
        r#"
        INSERT INTO reveals (id, snatch_id, meme_id, revealed_ratio, created_at)
        VALUES (?, ?, ?, ?, ?)
        "#,
    )
    .bind(&reveal_id)
    .bind(&payload.snatch_id)
    .bind(&meme_id)
    .bind(ratio)
    .bind(&now)
    .execute(&state.db)
    .await?;

    sqlx::query("UPDATE snatches SET opened_at = ? WHERE id = ?")
        .bind(now)
        .bind(&payload.snatch_id)
        .execute(&state.db)
        .await?;

    Ok(Json(RevealResponse {
        reveal_id,
        meme,
        revealed_ratio: ratio,
        message: "衝撃の真実！神バズり確定！".to_string(),
    }))
}

async fn sync_votes(State(state): State<AppState>) -> Result<Json<VoteSyncResponse>, AppError> {
    let mut last_sync = state.last_sync.lock().await;
    if last_sync.is_some_and(|at| at.elapsed() < SYNC_INTERVAL) {
        return Ok(Json(VoteSyncResponse {
            fetched_rows: 0,
            inserted_rows: 0,
            total_rows: count_votes(&state.db).await?,
        }));
    }
    let result = sync_votes_from_sheet(&state.db, &state.sheet_url)
        .await
        .map_err(|error| AppError {
            status: StatusCode::BAD_GATEWAY,
            message: format!("{error:#}"),
        })?;
    *last_sync = Some(Instant::now());
    Ok(Json(result))
}

async fn count_votes(db: &SqlitePool) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM vote_logs")
        .fetch_one(db)
        .await
}

async fn sync_votes_from_sheet(db: &SqlitePool, source_url: &str) -> Result<VoteSyncResponse> {
    let mut response = reqwest::Client::builder()
        .timeout(SHEET_TIMEOUT)
        .build()?
        .get(source_url)
        .send()
        .await?
        .error_for_status()?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            body.len() + chunk.len() <= SHEET_MAX_BYTES,
            "vote sheet is larger than {SHEET_MAX_BYTES} bytes"
        );
        body.extend_from_slice(&chunk);
    }
    let imported_at = Utc::now().to_rfc3339();
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(body.as_slice());
    let mut fetched_rows = 0usize;
    let mut inserted_rows = 0u64;
    let mut tx = db.begin().await?;

    for record in reader.records() {
        let record = record?;
        if record.len() < 5 {
            continue;
        }
        let voted_at = clean_csv_cell(&record[0]);
        let meme_id = clean_csv_cell(&record[1]);
        let action = clean_csv_cell(&record[2]);
        let meme_name = clean_csv_cell(&record[3]);
        let era = clean_csv_cell(&record[4]);
        if voted_at.is_empty() || meme_id.is_empty() || action.is_empty() {
            continue;
        }
        fetched_rows += 1;
        let id = stable_vote_id(&voted_at, &meme_id, &action, &meme_name, &era);
        let result = sqlx::query(
            r#"
            INSERT OR IGNORE INTO vote_logs (
              id, voted_at, meme_id, action, meme_name, era, source_url, imported_at
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(id)
        .bind(voted_at)
        .bind(meme_id)
        .bind(action)
        .bind(meme_name)
        .bind(era)
        .bind(source_url)
        .bind(&imported_at)
        .execute(&mut *tx)
        .await?;
        inserted_rows += result.rows_affected();
    }
    tx.commit().await?;

    Ok(VoteSyncResponse {
        fetched_rows,
        inserted_rows,
        total_rows: count_votes(db).await?,
    })
}

async fn find_meme(db: &SqlitePool, id: &str) -> Result<Meme, AppError> {
    let row = sqlx::query("SELECT * FROM memes WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("meme not found"))?;
    Ok(row_to_meme(row))
}

fn row_to_meme(row: sqlx::sqlite::SqliteRow) -> Meme {
    Meme {
        id: row.get("id"),
        name: row.get("name"),
        name_en: row.get("name_en"),
        description: row.get("description"),
        origin: row.get("origin"),
        year: row.get("year"),
        era: row.get("era"),
        platform: parse_json_array(row.get("platform_json")),
        context: row.get("context"),
        visual_features: row.get("visual_features"),
        tags: parse_json_array(row.get("tags_json")),
        region: row.get("region"),
        format: parse_json_array(row.get("format_json")),
        source: row.get("source"),
        nsfw: row.get::<i64, _>("nsfw") != 0,
    }
}

fn parse_json_array(value: String) -> Vec<String> {
    serde_json::from_str(&value).unwrap_or_default()
}

fn clean_csv_cell(value: &str) -> String {
    value.trim().to_string()
}

fn stable_vote_id(
    voted_at: &str,
    meme_id: &str,
    action: &str,
    meme_name: &str,
    era: &str,
) -> String {
    let input = format!("{voted_at}|{meme_id}|{action}|{meme_name}|{era}");
    let mut hash = 0xcbf29ce484222325u64;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("vote-{hash:016x}")
}

fn workspace_path(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path)
}

#[derive(Debug)]
struct AppError {
    status: StatusCode,
    message: String,
}

impl AppError {
    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }
}

impl<E> From<E> for AppError
where
    E: std::error::Error,
{
    fn from(error: E) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: error.to_string(),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let message = if self.status.is_server_error() {
            // DB や取りに行った先の文には中の事情が入るので、返さずログに残す
            tracing::error!("{}", self.message);
            "internal error".to_string()
        } else {
            self.message
        };
        let body = Json(serde_json::json!({ "error": message }));
        (self.status, body).into_response()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    async fn serve(router: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
        format!("http://{addr}")
    }

    /// 本物と同じ道をメモリ上の DB で立てる。返すのは API の頭と DB
    async fn start(sheet_url: &str) -> (String, SqlitePool) {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(db_options().filename(":memory:"))
            .await
            .unwrap();
        migrate(&db).await.unwrap();
        seed_memes(&db).await.unwrap();
        let base = serve(app(AppState::new(db.clone(), sheet_url.to_string()))).await;
        (format!("{base}/api"), db)
    }

    async fn post(url: String, from: &str, body: String) -> (StatusCode, String) {
        let response = reqwest::Client::new()
            .post(url)
            .header("content-type", "application/json")
            .header("x-real-ip", from)
            .body(body)
            .send()
            .await
            .unwrap();
        (response.status(), response.text().await.unwrap())
    }

    fn snatch(source_area: &str) -> String {
        serde_json::json!({ "meme_id": "nulpo_ga", "source_area": source_area, "timing_score": 0.9 })
            .to_string()
    }

    #[tokio::test]
    async fn snatch_does_not_store_text_from_the_caller() {
        let (api, db) = start("").await;
        let (status, _) = post(
            format!("{api}/snatches"),
            "192.0.2.1",
            snatch("なんでも書ける"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let saved: String = sqlx::query_scalar("SELECT source_area FROM snatches")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(saved, find_meme(&db, "nulpo_ga").await.unwrap().platform[0]);

        let (status, _) = post(
            format!("{api}/snatches"),
            "192.0.2.1",
            snatch(&"A".repeat(2000)),
        )
        .await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    /// DB が上限まで埋まっていても、古い記録がどいて新しい記録が入り、票はそのまま残る
    #[tokio::test]
    async fn old_records_make_room_but_votes_stay() {
        let (api, db) = start("").await;
        let count = |sql: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query_scalar::<_, i64>(sql)
                    .fetch_one(&db)
                    .await
                    .unwrap()
            }
        };
        for sql in [
            "INSERT INTO snatches SELECT 's' || i, 'nulpo_ga', '2ch', 0.9, 'MF-' || i, '2026-05-01T00:00:00+00:00', NULL FROM n",
            "INSERT INTO reveals SELECT 'r' || i, 's' || i, 'nulpo_ga', 0.9, '2026-05-01T00:00:00+00:00' FROM n",
            "INSERT INTO vote_logs SELECT 'v' || i, i, 'nulpo_ga', 'collect', 'name', 'era', '', '' FROM n WHERE i <= 500",
        ] {
            let rows =
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?)";
            sqlx::query(&format!("{rows} {sql}"))
                .bind(RECORDS_KEPT + 5_000)
                .execute(&db)
                .await
                .unwrap();
        }
        let full = count("PRAGMA page_count").await;
        sqlx::query(&format!("PRAGMA max_page_count = {full}"))
            .execute(&db)
            .await
            .unwrap();

        for _ in 0..50 {
            let (status, body) = post(format!("{api}/snatches"), "192.0.2.1", snatch("")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let made: serde_json::Value = serde_json::from_str(&body).unwrap();
            let reveal =
                serde_json::json!({ "snatch_id": made["snatch_id"], "revealed_ratio": 1.0 });
            let (status, body) =
                post(format!("{api}/reveals"), "192.0.2.1", reveal.to_string()).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }

        assert!(count("SELECT COUNT(*) FROM snatches").await <= RECORDS_KEPT + 1);
        assert!(count("SELECT COUNT(*) FROM reveals").await <= RECORDS_KEPT + 1);
        assert_eq!(
            count("SELECT COUNT(*) FROM snatches WHERE id = 's1'").await,
            0
        );
        assert_eq!(count("SELECT COUNT(*) FROM vote_logs").await, 500);
        let ranking = reqwest::get(format!("{api}/ranking"))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(ranking.contains(r#""collect_count":500"#), "{ranking}");
    }

    #[tokio::test]
    async fn calls_are_counted_per_address() {
        let (api, _) = start("").await;
        let health = |from: &'static str| {
            let request = reqwest::Client::new()
                .get(format!("{api}/health"))
                .header("x-real-ip", from);
            async move { request.send().await.unwrap().status() }
        };
        for _ in 0..120 {
            assert_eq!(health("192.0.2.1").await, StatusCode::OK);
        }
        assert_eq!(health("192.0.2.1").await, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(health("192.0.2.2").await, StatusCode::OK);
    }

    #[tokio::test]
    async fn sheet_is_fetched_once_for_many_syncs() {
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let sheet = serve(Router::new().fallback(get(|| async {
            HITS.fetch_add(1, Ordering::SeqCst);
            "2026/05/01 10:00:00,nulpo_ga,collect,name,era\n"
        })))
        .await;
        let (api, _) = start(&sheet).await;
        let calls = (0..20).map(|_| {
            tokio::spawn(post(
                format!("{api}/votes/sync"),
                "192.0.2.1",
                String::new(),
            ))
        });
        for call in calls.collect::<Vec<_>>() {
            let (status, body) = call.await.unwrap();
            assert_eq!(status, StatusCode::OK);
            assert!(body.contains(r#""total_rows":1"#), "{body}");
        }
        assert_eq!(HITS.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn oversized_sheet_is_refused_without_telling_where_it_is() {
        let sheet =
            serve(Router::new().fallback(get(|| async { "x".repeat(SHEET_MAX_BYTES + 1) }))).await;
        let (api, _) = start(&format!("{sheet}/secret-path")).await;
        let (status, body) = post(format!("{api}/votes/sync"), "192.0.2.1", String::new()).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert!(
            !body.contains("secret-path") && !body.contains("sheet"),
            "{body}"
        );
    }

    #[tokio::test]
    async fn unreachable_sheet_does_not_leak_its_address() {
        let (api, _) = start("http://127.0.0.1:1/secret-path").await;
        let (status, body) = post(format!("{api}/votes/sync"), "192.0.2.1", String::new()).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert!(!body.contains("secret-path"), "{body}");
    }
}
