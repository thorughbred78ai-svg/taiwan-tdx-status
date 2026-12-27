// 台灣 TDX API 狀態監控平台 / Taiwan TDX API Status Monitor
// Creator: HHHuang. License: MIT.
//
// 目的：讓 TDX 開發者快速判斷「是我壞了，還是 TDX 壞了」。
// 功能：多 endpoint 可用率/延遲探測、歷史趨勢、狀態分級、本機配額用量計數、
//       資料新鮮度檢查、異常 Telegram 推播範例（telegram/）。
//
// 資料來源（2026-12-26 實測）：
//   交通部 TDX 運輸資料流通服務 https://tdx.transportdata.tw/
//   Token：POST /auth/realms/TDXConnect/protocol/openid-connect/token（實測 200，
//          expires_in 86400）。API 需 Authorization: Bearer + Accept: application/json，
//          查詢參數 $ 必須 URL-encode（%24top），未 encode 實測回 500。
//   探測 endpoint（$top=1 最小流量）：公車路線/ETA、自行車站點/即時、
//          停車即時、充電樁即時、台鐵站點、桃園捷運站點。
// 金鑰：只讀環境變數 TDX_CLIENT_ID / TDX_CLIENT_SECRET（建議放
//       ~/.config/taiwan-open/tdx.env mode 600 以 systemd EnvironmentFile 載入），
//       不寫入 repo、不記錄、不回傳前端、不外傳至 TDX 以外。
// 配額：TDX 官方配額依訂閱方案而定，本平台只做「本機呼叫計數」與使用者自訂
//       每日上限（TDX_DAILY_LIMIT，預設 0=未設定不判讀）之頻率警示，
//       不宣稱官方剩餘配額。Token endpoint 官方限制每 Client_Id 20 次/分鐘。
// 誠實邊界：探測失敗/無金鑰/無更新時間一律「無法判讀」，不標示安全/正常；
//       可用率僅為本機探測樣本，非 TDX 官方 SLA。非官方工具。
// 上游抓取以系統 curl 子程序進行（與同系列專案一致）；探測結果快取 60 秒。

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{Html, IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const INDEX: &str = include_str!("index.html");
const TDX_BASE: &str = "https://tdx.transportdata.tw/api/basic";
const TDX_TOKEN_URL: &str =
    "https://tdx.transportdata.tw/auth/realms/TDXConnect/protocol/openid-connect/token";
const APP_UA: &str = "taiwan-tdx-status/1.0 (open source; contact via GitHub)";
const CACHE_TTL_SECS: u64 = 60;
const HISTORY_CAP: usize = 500;

// (id, zh, en, path with %24-encoded query, freshness field candidates)
const ENDPOINTS: &[(&str, &str, &str, &str)] = &[
    ("bus_route_taoyuan", "公車路線（桃園）", "Bus routes (Taoyuan)", "/v2/Bus/Route/City/Taoyuan?%24top=1&%24format=JSON"),
    ("bus_eta_taipei", "公車即時到站（臺北）", "Bus ETA (Taipei)", "/v2/Bus/EstimatedTimeOfArrival/City/Taipei?%24top=1&%24format=JSON"),
    ("bike_station_taoyuan", "公共自行車站點（桃園）", "Bike stations (Taoyuan)", "/v2/Bike/Station/City/Taoyuan?%24top=1&%24format=JSON"),
    ("bike_availability_taoyuan", "公共自行車即時（桃園）", "Bike availability (Taoyuan)", "/v2/Bike/Availability/City/Taoyuan?%24top=1&%24format=JSON"),
    ("parking_availability_taoyuan", "停車即時剩位（桃園）", "Parking availability (Taoyuan)", "/v1/Parking/OffStreet/ParkingAvailability/City/Taoyuan?%24top=1&%24format=JSON"),
    ("ev_connector_taoyuan", "充電樁即時狀態（桃園）", "EV connector live status (Taoyuan)", "/v1/EV/ConnectorLiveStatus/City/Taoyuan?%24top=1&%24format=JSON"),
    ("rail_tra_station", "台鐵站點", "TRA stations", "/v2/Rail/TRA/Station?%24top=1&%24format=JSON"),
    ("metro_taoyuan_station", "桃園捷運站點", "Taoyuan Metro stations", "/v2/Rail/Metro/Station/TYMC?%24top=1&%24format=JSON"),
];

fn now_epoch() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Parse "2026-12-26T13:19:02+08:00" (or Z) to epoch seconds. None if unparseable.
fn parse_iso_epoch(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 { return None; }
    let date: Vec<i64> = s[0..10].split('-').filter_map(|p| p.parse().ok()).collect();
    let time: Vec<i64> = s[11..19].split(':').filter_map(|p| p.parse().ok()).collect();
    if date.len() != 3 || time.len() != 3 { return None; }
    let (y, m, d) = (date[0], date[1], date[2]);
    // days from civil (Howard Hinnant algorithm)
    let yy = if m <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut epoch = days * 86400 + time[0] * 3600 + time[1] * 60 + time[2];
    let rest = &s[19..];
    if rest.starts_with('Z') || rest.is_empty() {
        // UTC
    } else if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let sign: i64 = if rest.starts_with('-') { -1 } else { 1 };
        let oh: i64 = rest[1..3].parse().ok()?;
        let om: i64 = rest[4..6].parse().ok()?;
        epoch -= sign * (oh * 3600 + om * 60);
    } else {
        return None;
    }
    Some(epoch)
}

/// Status grade from HTTP status + latency. Unknown is never "ok".
fn grade(status: Option<u16>, latency_ms: Option<u64>) -> &'static str {
    match status {
        None => "unknown",
        Some(200..=299) => match latency_ms {
            Some(ms) if ms <= 1000 => "ok",
            Some(ms) if ms <= 3000 => "slow",
            Some(_) => "very_slow",
            None => "unknown",
        },
        Some(401) | Some(403) => "auth_error",
        Some(429) => "rate_limited",
        Some(500..=599) => "upstream_error",
        Some(_) => "error",
    }
}

/// Freshness grade from data age seconds. Missing age is never "fresh".
fn freshness_grade(age_secs: Option<i64>) -> &'static str {
    match age_secs {
        None => "unknown",
        Some(a) if a < -300 => "unknown", // clock skew / future data: cannot judge
        Some(a) if a <= 300 => "fresh",
        Some(a) if a <= 1800 => "recent",
        Some(a) if a <= 86400 => "stale",
        Some(_) => "very_stale",
    }
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Probe {
    id: String,
    name_zh: String,
    name_en: String,
    path: String,
    status: Option<u16>,
    latency_ms: Option<u64>,
    grade: String,
    items: Option<usize>,
    data_time: Option<String>,
    data_age_secs: Option<i64>,
    freshness: String,
    error: Option<String>,
    probed_at: i64,
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct Quota {
    day: String,
    calls_today: u64,
    token_calls_today: u64,
    calls_by_endpoint: HashMap<String, u64>,
    recent_call_epochs: Vec<i64>,
}

impl Quota {
    fn roll_day(&mut self, today: &str) {
        if self.day != today {
            self.day = today.to_string();
            self.calls_today = 0;
            self.token_calls_today = 0;
            self.calls_by_endpoint.clear();
        }
    }
    fn record(&mut self, endpoint: &str, epoch: i64) {
        self.calls_today += 1;
        *self.calls_by_endpoint.entry(endpoint.to_string()).or_insert(0) += 1;
        self.recent_call_epochs.push(epoch);
        self.recent_call_epochs.retain(|e| epoch - *e <= 3600);
    }
    fn calls_last_minute(&self, epoch: i64) -> usize {
        self.recent_call_epochs.iter().filter(|e| (0..60).contains(&(epoch - **e))).count()
    }
}

fn today_taipei(epoch: i64) -> String {
    // Asia/Taipei = UTC+8, no DST.
    let t = epoch + 8 * 3600;
    let days = t.div_euclid(86400);
    // civil from days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

struct AppState {
    token: Mutex<Option<(String, i64)>>, // (token, expires_epoch)
    cache: Mutex<Option<(Instant, Vec<Probe>)>>,
    history: Mutex<Vec<Probe>>,
    quota: Mutex<Quota>,
    last_activity: Mutex<Instant>,
}

fn data_dir() -> std::path::PathBuf {
    std::env::var("TDX_STATUS_DATA_DIR").map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("data"))
}

fn load_json<T: for<'de> Deserialize<'de> + Default>(name: &str) -> T {
    let p = data_dir().join(name);
    std::fs::read_to_string(p).ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_json<T: Serialize>(name: &str, v: &T) {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(s) = serde_json::to_string(v) {
        let tmp = dir.join(format!("{name}.tmp"));
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join(name));
        }
    }
}

fn curl_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Fetch via curl; headers/post data via stdin config so secrets never hit argv/logs.
async fn curl_fetch(url: &str, headers: &[(&str, &str)], post_data: Option<&str>, timeout_secs: u64)
    -> Result<(u16, Vec<u8>), String>
{
    let mut cfg = String::new();
    cfg.push_str("silent\nshow-error\ncompressed\n");
    cfg.push_str(&format!("max-time = {timeout_secs}\n"));
    cfg.push_str(&format!("user-agent = \"{}\"\n", curl_escape(APP_UA)));
    cfg.push_str("write-out = \"\\n%{http_code}\"\n");
    for (k, v) in headers {
        cfg.push_str(&format!("header = \"{}: {}\"\n", curl_escape(k), curl_escape(v)));
    }
    if let Some(data) = post_data {
        cfg.push_str(&format!("data = \"{}\"\n", curl_escape(data)));
    }
    cfg.push_str(&format!("url = \"{}\"\n", curl_escape(url)));
    let mut child = tokio::process::Command::new("curl")
        .args(["-K", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl spawn failed: {e}"))?;
    use tokio::io::AsyncWriteExt;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(cfg.as_bytes()).await;
    }
    let out = child.wait_with_output().await.map_err(|e| format!("curl wait failed: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (body, code) = match text.rfind('\n') {
        Some(i) => (text[..i].to_string(), text[i + 1..].trim().parse::<u16>().unwrap_or(0)),
        None => (text, 0),
    };
    if code == 0 {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "upstream empty response".into() } else { err });
    }
    Ok((code, body.into_bytes()))
}

async fn get_token(state: &AppState) -> Result<String, String> {
    let now = now_epoch();
    if let Some((tok, exp)) = state.token.lock().unwrap().clone() {
        if exp - now > 300 { return Ok(tok); }
    }
    let id = std::env::var("TDX_CLIENT_ID").unwrap_or_default();
    let secret = std::env::var("TDX_CLIENT_SECRET").unwrap_or_default();
    if id.trim().is_empty() || secret.trim().is_empty() {
        return Err("no_key".into());
    }
    let form = format!(
        "grant_type=client_credentials&client_id={}&client_secret={}",
        url_encode(id.trim()), url_encode(secret.trim())
    );
    {
        let mut q = state.quota.lock().unwrap();
        q.roll_day(&today_taipei(now));
        q.token_calls_today += 1;
    }
    let (status, body) = curl_fetch(TDX_TOKEN_URL,
        &[("Content-Type", "application/x-www-form-urlencoded")], Some(&form), 20).await?;
    if status != 200 {
        return Err(format!("token_http_{status}"));
    }
    let v: Value = serde_json::from_slice(&body).map_err(|_| "token_parse_error".to_string())?;
    let tok = v["access_token"].as_str().ok_or("token_missing")?.to_string();
    let expires = v["expires_in"].as_i64().unwrap_or(3600);
    *state.token.lock().unwrap() = Some((tok.clone(), now + expires));
    Ok(tok)
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn extract_data_time(v: &Value) -> Option<String> {
    let first = if v.is_array() { v.get(0)? } else { v };
    for key in ["UpdateTime", "SrcUpdateTime", "DataTime", "UpdateDateTime"] {
        if let Some(s) = first[key].as_str() {
            if parse_iso_epoch(s).is_some() { return Some(s.to_string()); }
        }
    }
    None
}

async fn probe_all(state: &Arc<AppState>) -> Vec<Probe> {
    let now = now_epoch();
    let token = get_token(state).await;
    let mut probes = Vec::new();
    for (id, zh, en, path) in ENDPOINTS {
        let mut p = Probe {
            id: id.to_string(), name_zh: zh.to_string(), name_en: en.to_string(),
            path: path.to_string(), status: None, latency_ms: None,
            grade: "unknown".into(), items: None, data_time: None,
            data_age_secs: None, freshness: "unknown".into(), error: None,
            probed_at: now,
        };
        match &token {
            Err(e) => { p.error = Some(e.clone()); }
            Ok(tok) => {
                {
                    let mut q = state.quota.lock().unwrap();
                    q.roll_day(&today_taipei(now));
                    q.record(id, now);
                }
                let url = format!("{TDX_BASE}{path}");
                let auth = format!("Bearer {tok}");
                let t0 = Instant::now();
                match curl_fetch(&url, &[("Authorization", &auth), ("Accept", "application/json")], None, 20).await {
                    Ok((status, body)) => {
                        p.status = Some(status);
                        p.latency_ms = Some(t0.elapsed().as_millis() as u64);
                        if (200..300).contains(&status) {
                            if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                                p.items = if v.is_array() { v.as_array().map(|a| a.len()) } else { None };
                                p.data_time = extract_data_time(&v);
                                p.data_age_secs = p.data_time.as_deref()
                                    .and_then(parse_iso_epoch).map(|e| now - e);
                            }
                        } else {
                            p.error = Some(format!("http_{status}"));
                        }
                    }
                    Err(e) => {
                        p.latency_ms = Some(t0.elapsed().as_millis() as u64);
                        p.error = Some(e.chars().take(200).collect());
                    }
                }
            }
        }
        p.grade = grade(p.status, p.latency_ms).to_string();
        p.freshness = freshness_grade(p.data_age_secs).to_string();
        probes.push(p);
    }
    {
        let mut h = state.history.lock().unwrap();
        h.extend(probes.iter().cloned());
        if h.len() > HISTORY_CAP {
            let excess = h.len() - HISTORY_CAP;
            h.drain(..excess);
        }
        save_json("history.json", &*h);
    }
    {
        let q = state.quota.lock().unwrap();
        save_json("quota.json", &*q);
    }
    *state.cache.lock().unwrap() = Some((Instant::now(), probes.clone()));
    probes
}

fn summary(probes: &[Probe], history: &[Probe]) -> Value {
    let total = probes.len();
    let ok = probes.iter().filter(|p| p.grade == "ok" || p.grade == "slow").count();
    let unknown = probes.iter().filter(|p| p.grade == "unknown").count();
    let lat: Vec<u64> = probes.iter().filter_map(|p| p.latency_ms).collect();
    let avg_lat = if lat.is_empty() { None } else { Some(lat.iter().sum::<u64>() / lat.len() as u64) };
    // availability from local probe history only (labelled as such)
    let hist_total = history.len();
    let hist_ok = history.iter().filter(|p| matches!(p.status, Some(200..=299))).count();
    let availability = if hist_total == 0 { None }
        else { Some((hist_ok as f64) * 100.0 / (hist_total as f64)) };
    json!({
        "endpoints_total": total,
        "endpoints_ok": ok,
        "endpoints_unknown": unknown,
        "avg_latency_ms": avg_lat,
        "history_samples": hist_total,
        "history_availability_pct": availability,
        "availability_note_zh": "可用率為本機探測樣本統計，非 TDX 官方 SLA；無法判讀不計入正常",
        "availability_note_en": "Availability is from local probe samples, not an official TDX SLA; unknown is never counted as ok",
    })
}

async fn api_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let cached = {
        let c = state.cache.lock().unwrap();
        match &*c {
            Some((t, probes)) if t.elapsed() < Duration::from_secs(CACHE_TTL_SECS) => Some(probes.clone()),
            _ => None,
        }
    };
    let probes = match cached {
        Some(p) => p,
        None => probe_all(&state).await,
    };
    let history = state.history.lock().unwrap().clone();
    Json(json!({
        "probed_at": probes.first().map(|p| p.probed_at),
        "has_key": !std::env::var("TDX_CLIENT_ID").unwrap_or_default().trim().is_empty(),
        "summary": summary(&probes, &history),
        "endpoints": probes,
        "disclaimer_zh": "非官方工具；無法判讀不代表正常，正式狀態以 TDX 官方監控為準",
        "disclaimer_en": "Unofficial tool; unknown does not mean ok. Official TDX monitoring prevails.",
        "official_monitor": "https://tdx.transportdata.tw/api-service/monitorUptimerobot",
    }))
}

async fn api_probe(State(state): State<Arc<AppState>>) -> Json<Value> {
    let probes = probe_all(&state).await;
    let history = state.history.lock().unwrap().clone();
    Json(json!({ "summary": summary(&probes, &history), "endpoints": probes }))
}

async fn api_history(State(state): State<Arc<AppState>>) -> Json<Value> {
    let history = state.history.lock().unwrap().clone();
    Json(json!({ "samples": history.len(), "history": history }))
}

async fn api_quota(State(state): State<Arc<AppState>>) -> Json<Value> {
    let now = now_epoch();
    let mut q = state.quota.lock().unwrap();
    q.roll_day(&today_taipei(now));
    let daily_limit: u64 = std::env::var("TDX_DAILY_LIMIT").ok()
        .and_then(|s| s.parse().ok()).unwrap_or(0);
    let pct = if daily_limit == 0 { None }
        else { Some(q.calls_today as f64 * 100.0 / daily_limit as f64) };
    let alert = match pct {
        None => "unknown",
        Some(p) if p >= 100.0 => "exceeded",
        Some(p) if p >= 80.0 => "warning",
        Some(_) => "ok",
    };
    Json(json!({
        "day": q.day,
        "calls_today": q.calls_today,
        "token_calls_today": q.token_calls_today,
        "calls_last_minute": q.calls_last_minute(now),
        "calls_by_endpoint": q.calls_by_endpoint,
        "daily_limit_user_set": daily_limit,
        "usage_pct_of_user_limit": pct,
        "alert": alert,
        "note_zh": "本機呼叫計數，非 TDX 官方剩餘配額；每日上限由使用者依訂閱方案以 TDX_DAILY_LIMIT 自訂，未設定時不判讀。Token endpoint 官方限制每 Client_Id 20 次/分鐘。",
        "note_en": "Local call counts, not official remaining TDX quota. Set TDX_DAILY_LIMIT per your subscription plan; unset means no judgement. Token endpoint limit: 20 calls/min per Client_Id.",
    }))
}

async fn api_endpoints() -> Json<Value> {
    let list: Vec<Value> = ENDPOINTS.iter().map(|(id, zh, en, path)| json!({
        "id": id, "name_zh": zh, "name_en": en, "path": path,
    })).collect();
    Json(json!({ "endpoints": list }))
}

async fn api_export_csv(State(state): State<Arc<AppState>>) -> Response {
    let history = state.history.lock().unwrap().clone();
    let mut out = String::from("probed_at,endpoint_id,status,latency_ms,grade,items,data_time,data_age_secs,freshness,error\n");
    for p in &history {
        out.push_str(&format!("{},{},{},{},{},{},{},{},{},{}\n",
            p.probed_at, csv_escape(&p.id),
            p.status.map(|s| s.to_string()).unwrap_or_default(),
            p.latency_ms.map(|s| s.to_string()).unwrap_or_default(),
            csv_escape(&p.grade),
            p.items.map(|s| s.to_string()).unwrap_or_default(),
            csv_escape(p.data_time.as_deref().unwrap_or("")),
            p.data_age_secs.map(|s| s.to_string()).unwrap_or_default(),
            csv_escape(&p.freshness),
            csv_escape(p.error.as_deref().unwrap_or(""))));
    }
    ([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], out).into_response()
}

async fn healthz() -> Json<Value> {
    Json(json!({ "status": "ok", "service": "taiwan-tdx-status", "version": env!("CARGO_PKG_VERSION") }))
}

async fn index() -> Html<&'static str> { Html(INDEX) }

#[tokio::main]
async fn main() {
    let history: Vec<Probe> = load_json("history.json");
    let quota: Quota = load_json("quota.json");
    let state = Arc::new(AppState {
        token: Mutex::new(None),
        cache: Mutex::new(None),
        history: Mutex::new(history),
        quota: Mutex::new(quota),
        last_activity: Mutex::new(Instant::now()),
    });
    let activity_state = state.clone();
    let app = Router::new()
        .route("/", get(index))
        .route("/healthz", get(healthz))
        .route("/api/status", get(api_status))
        .route("/api/probe", post(api_probe))
        .route("/api/history", get(api_history))
        .route("/api/quota", get(api_quota))
        .route("/api/endpoints", get(api_endpoints))
        .route("/api/export.csv", get(api_export_csv))
        .layer(axum::middleware::from_fn(move |req: axum::extract::Request, next: axum::middleware::Next| {
            let st = activity_state.clone();
            async move {
                *st.last_activity.lock().unwrap() = Instant::now();
                next.run(req).await
            }
        }))
        .with_state(state.clone());

    // systemd socket activation (fd 3) or direct bind 127.0.0.1:8927
    let listener = if std::env::var("LISTEN_FDS").map(|v| v != "0").unwrap_or(false) {
        use std::os::unix::io::FromRawFd;
        let std_listener = unsafe { std::net::TcpListener::from_raw_fd(3) };
        if let Err(e) = std_listener.set_nonblocking(true) { eprintln!("error: socket-activation listener: {e}"); std::process::exit(1); }
        match tokio::net::TcpListener::from_std(std_listener) { Ok(v) => v, Err(e) => { eprintln!("error: socket-activation listener: {e}"); std::process::exit(1); } }
    } else {
        let port: u16 = std::env::var("PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(8927);
        match tokio::net::TcpListener::bind(std::env::var("BIND_ADDR").unwrap_or_else(|_| format!("127.0.0.1:{port}"))).await { Ok(v) => v, Err(e) => { eprintln!("error: cannot bind: {e} (address already in use or invalid; set PORT or BIND_ADDR to a free address)"); std::process::exit(1); } }
    };
    eprintln!("taiwan-tdx-status listening on {:?}", listener.local_addr());

    let idle_secs: u64 = std::env::var("IDLE_TIMEOUT_SECS").ok()
        .and_then(|s| s.parse().ok()).unwrap_or(600);
    if idle_secs > 0 {
        let st = state.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                if st.last_activity.lock().unwrap().elapsed() > Duration::from_secs(idle_secs) {
                    eprintln!("idle {idle_secs}s, exiting for socket activation");
                    std::process::exit(0);
                }
            }
        });
    }
    if let Err(e) = axum::serve(listener, app).await { eprintln!("error: server failed: {e}"); std::process::exit(1); }
    let _ = StatusCode::OK;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_unknown_never_ok() {
        assert_eq!(grade(None, None), "unknown");
        assert_eq!(grade(Some(200), None), "unknown");
        assert_eq!(grade(Some(200), Some(100)), "ok");
        assert_eq!(grade(Some(200), Some(2000)), "slow");
        assert_eq!(grade(Some(200), Some(5000)), "very_slow");
        assert_eq!(grade(Some(401), Some(100)), "auth_error");
        assert_eq!(grade(Some(429), Some(100)), "rate_limited");
        assert_eq!(grade(Some(500), Some(100)), "upstream_error");
    }

    #[test]
    fn freshness_unknown_never_fresh() {
        assert_eq!(freshness_grade(None), "unknown");
        assert_eq!(freshness_grade(Some(-10000)), "unknown");
        assert_eq!(freshness_grade(Some(60)), "fresh");
        assert_eq!(freshness_grade(Some(900)), "recent");
        assert_eq!(freshness_grade(Some(3600)), "stale");
        assert_eq!(freshness_grade(Some(200000)), "very_stale");
    }

    #[test]
    fn iso_parse_taipei() {
        // 2026-12-26T13:19:02+08:00 == 2026-12-26T05:19:02Z
        let a = parse_iso_epoch("2026-12-26T13:19:02+08:00").unwrap();
        let b = parse_iso_epoch("2026-12-26T05:19:02Z").unwrap();
        assert_eq!(a, b);
        assert!(parse_iso_epoch("not-a-date").is_none());
        assert!(parse_iso_epoch("").is_none());
    }

    #[test]
    fn today_taipei_rolls_at_utc16() {
        // 2026-12-26T16:00:00Z is 2026-12-27 in Taipei
        let e = parse_iso_epoch("2026-12-26T16:00:00Z").unwrap();
        assert_eq!(today_taipei(e), "2026-12-27");
        let e2 = parse_iso_epoch("2026-12-26T05:19:02Z").unwrap();
        assert_eq!(today_taipei(e2), "2026-12-26");
    }

    #[test]
    fn quota_counts_and_minute_window() {
        let mut q = Quota::default();
        q.roll_day("2026-12-26");
        q.record("bus", 1000);
        q.record("bus", 1030);
        q.record("bike", 2000);
        assert_eq!(q.calls_today, 3);
        assert_eq!(q.calls_by_endpoint["bus"], 2);
        assert_eq!(q.calls_last_minute(1050), 2);
        q.roll_day("2026-12-27");
        assert_eq!(q.calls_today, 0);
    }

    #[test]
    fn csv_escape_quotes() {
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("plain"), "plain");
    }

    #[test]
    fn endpoints_use_encoded_dollar() {
        for (_, _, _, path) in ENDPOINTS {
            assert!(path.contains("%24top=1"), "path must URL-encode $: {path}");
            assert!(!path.contains("$top"));
        }
    }

    #[test]
    fn extract_data_time_fields() {
        let v = json!([{"UpdateTime": "2026-12-26T13:19:02+08:00"}]);
        assert_eq!(extract_data_time(&v).as_deref(), Some("2026-12-26T13:19:02+08:00"));
        let v2 = json!([{"StationID": "1"}]);
        assert!(extract_data_time(&v2).is_none());
    }
}
