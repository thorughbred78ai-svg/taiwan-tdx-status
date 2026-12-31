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
service_core::define_global_allocator!();

use axum::{
    extract::{Path, Query, State},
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

mod ai_feature;
mod ai_status;
const INDEX: &str = include_str!("index.html");
const TDX_BASE: &str = "https://tdx.transportdata.tw/api/basic";
const TDX_TOKEN_URL: &str =
    "https://tdx.transportdata.tw/auth/realms/TDXConnect/protocol/openid-connect/token";
const APP_UA: &str = "taiwan-tdx-status/1.1 (open source; contact via GitHub)";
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

/// Parse "2026-12-26T13:19:02+08:00" (or Z) to epoch seconds. None if unparsable.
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
    tw_data_utils::csv_escape(s)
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
    tw_data_utils::url_encode(s)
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


// ---------- time series + indicators (v1.1.0) ----------
// Built only from locally stored probe samples (data/history.json, cap 500).
// Availability is a local-sample statistic, never an official TDX SLA;
// quota figures are local counts, never official remaining quota.

fn percentile(sorted: &[u64], pct: f64) -> Option<u64> {
    if sorted.is_empty() { return None; }
    let rank = (pct / 100.0 * sorted.len() as f64).ceil() as usize;
    Some(sorted[rank.saturating_sub(1).min(sorted.len() - 1)])
}

fn latency_stats(mut lat: Vec<u64>) -> Value {
    lat.sort_unstable();
    let avg = if lat.is_empty() { None } else { Some(lat.iter().sum::<u64>() / lat.len() as u64) };
    json!({
        "samples": lat.len(),
        "avg_ms": avg,
        "p50_ms": percentile(&lat, 50.0),
        "p95_ms": percentile(&lat, 95.0),
        "max_ms": lat.last(),
        "grade": match avg { None => "unknown", Some(a) if a <= 1000 => "ok",
            Some(a) if a <= 3000 => "slow", Some(_) => "very_slow" },
    })
}

fn sample_period(history: &[Probe]) -> Value {
    let rounds: std::collections::BTreeSet<i64> = history.iter().map(|p| p.probed_at).collect();
    json!({
        "from_epoch": history.iter().map(|p| p.probed_at).min(),
        "to_epoch": history.iter().map(|p| p.probed_at).max(),
        "samples": history.len(),
        "probe_rounds": rounds.len(),
        "history_cap": HISTORY_CAP,
        "note_zh": "歷線與指標僅來自本機探測樣本（上限 500 筆），樣本期間如上；可用率非 TDX 官方 SLA，配額為本機計數非官方剩餘配額。無樣本即無法判讀，不假造歷史。",
        "note_en": "Series and indicators come only from local probe samples (cap 500) over the period above; availability is not an official TDX SLA and quota is a local count, not official remaining quota. No samples means cannot judge; history is never fabricated.",
    })
}

/// All series ids: overall per-round + per-endpoint.
fn series_catalog() -> Vec<Value> {
    let mut out = vec![
        json!({"id":"availability_pct","name_zh":"每輪可用率（%）","name_en":"Availability per probe round (%)","unit":"%"}),
        json!({"id":"avg_latency_ms","name_zh":"每輪平均延遲","name_en":"Avg latency per probe round","unit":"ms"}),
        json!({"id":"fresh_endpoints","name_zh":"每輪資料新鮮 endpoint 數","name_en":"Endpoints with fresh data per round","unit":"count"}),
    ];
    for (id, zh, en, _) in ENDPOINTS {
        out.push(json!({"id":format!("latency_ms.{id}"),"name_zh":format!("延遲 {zh}"),"name_en":format!("Latency {en}"),"unit":"ms"}));
        out.push(json!({"id":format!("ok.{id}"),"name_zh":format!("可用 {zh}（1/0）"),"name_en":format!("Available {en} (1/0)"),"unit":"1/0"}));
        out.push(json!({"id":format!("data_age_secs.{id}"),"name_zh":format!("資料年齡 {zh}"),"name_en":format!("Data age {en}"),"unit":"s"}));
    }
    out
}

/// Points (epoch, value) for one series; None value = cannot judge that sample.
fn series_points(history: &[Probe], series: &str) -> Option<Vec<(i64, Option<f64>)>> {
    let mut sorted: Vec<&Probe> = history.iter().collect();
    sorted.sort_by_key(|p| p.probed_at);
    if let Some((metric, ep)) = series.split_once('.') {
        if !ENDPOINTS.iter().any(|e| e.0 == ep) { return None; }
        let pts = sorted.iter().filter(|p| p.id == ep).map(|p| {
            let v = match metric {
                "latency_ms" => p.latency_ms.map(|x| x as f64),
                "ok" => p.status.map(|st| if (200..300).contains(&st) { 1.0 } else { 0.0 }),
                "data_age_secs" => p.data_age_secs.map(|x| x as f64),
                _ => return None,
            };
            Some((p.probed_at, v))
        }).collect::<Option<Vec<_>>>()?;
        return Some(pts);
    }
    // overall per-round series
    let mut rounds: Vec<(i64, Vec<&Probe>)> = Vec::new();
    for p in sorted {
        match rounds.last_mut() {
            Some((t, v)) if *t == p.probed_at => v.push(p),
            _ => rounds.push((p.probed_at, vec![p])),
        }
    }
    let pts = rounds.iter().map(|(t, ps)| {
        let v = match series {
            "availability_pct" => {
                let judged: Vec<&&Probe> = ps.iter().filter(|p| p.status.is_some()).collect();
                if judged.is_empty() { None } else {
                    let ok = judged.iter().filter(|p| matches!(p.status, Some(200..=299))).count();
                    Some(ok as f64 * 100.0 / judged.len() as f64)
                }
            }
            "avg_latency_ms" => {
                let lat: Vec<u64> = ps.iter().filter_map(|p| p.latency_ms).collect();
                if lat.is_empty() { None } else { Some(lat.iter().sum::<u64>() as f64 / lat.len() as f64) }
            }
            "fresh_endpoints" => Some(ps.iter().filter(|p| p.freshness == "fresh").count() as f64),
            _ => return None,
        };
        Some((*t, v))
    }).collect::<Option<Vec<_>>>()?;
    Some(pts)
}

#[derive(Deserialize, Default)]
struct TsQuery { from: Option<i64>, to: Option<i64>, limit: Option<usize> }

async fn api_timeseries_catalog(State(state): State<Arc<AppState>>) -> Json<Value> {
    let history = state.history.lock().unwrap().clone();
    Json(json!({
        "series": series_catalog(),
        "sample_period": sample_period(&history),
        "usage": "GET /api/timeseries/{series_id} or /api/timeseries/{series_id}.csv ; query: from,to (epoch secs), limit",
    }))
}

async fn api_timeseries_one(State(state): State<Arc<AppState>>, Path(raw): Path<String>,
    Query(q): Query<TsQuery>) -> Response {
    let (series, csv) = match raw.strip_suffix(".csv") {
        Some(s) => (s.to_string(), true),
        None => (raw.clone(), false),
    };
    let history = state.history.lock().unwrap().clone();
    let pts = match series_points(&history, &series) {
        Some(p) => p,
        None => return (StatusCode::NOT_FOUND,
            Json(json!({"error":"unknown_series","series":series,
                "hint":"GET /api/timeseries lists valid series ids"}))).into_response(),
    };
    let mut pts: Vec<(i64, Option<f64>)> = pts.into_iter()
        .filter(|(t, _)| q.from.map(|f| *t >= f).unwrap_or(true) && q.to.map(|f| *t <= f).unwrap_or(true))
        .collect();
    if let Some(limit) = q.limit {
        if pts.len() > limit { pts.drain(..pts.len() - limit); }
    }
    if csv {
        let mut out = String::from("epoch,value\n");
        for (t, v) in &pts {
            out.push_str(&format!("{},{}\n", t, v.map(|x| x.to_string()).unwrap_or_default()));
        }
        return ([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], out).into_response();
    }
    let meta = series_catalog().into_iter().find(|m| m["id"] == series);
    Json(json!({
        "series": series,
        "name_zh": meta.as_ref().map(|m| m["name_zh"].clone()),
        "name_en": meta.as_ref().map(|m| m["name_en"].clone()),
        "unit": meta.as_ref().map(|m| m["unit"].clone()),
        "points": pts.iter().map(|(t, v)| json!({"t": t, "v": v})).collect::<Vec<_>>(),
        "sample_period": sample_period(&history),
    })).into_response()
}

async fn api_indicators(State(state): State<Arc<AppState>>) -> Json<Value> {
    let now = now_epoch();
    let history = state.history.lock().unwrap().clone();
    // latest probe per endpoint = max probed_at sample for that id
    let mut endpoints = Vec::new();
    let mut latest_grades: HashMap<String, usize> = HashMap::new();
    let mut latest_fresh: HashMap<String, usize> = HashMap::new();
    for (id, zh, en, _) in ENDPOINTS {
        let samples: Vec<&Probe> = history.iter().filter(|p| p.id == *id).collect();
        let judged: Vec<&&Probe> = samples.iter().filter(|p| p.status.is_some()).collect();
        let ok = judged.iter().filter(|p| matches!(p.status, Some(200..=299))).count();
        let availability = if judged.is_empty() { None }
            else { Some(ok as f64 * 100.0 / judged.len() as f64) };
        let latest = samples.iter().max_by_key(|p| p.probed_at);
        if let Some(l) = latest {
            *latest_grades.entry(l.grade.clone()).or_insert(0) += 1;
            *latest_fresh.entry(l.freshness.clone()).or_insert(0) += 1;
        }
        endpoints.push(json!({
            "id": id, "name_zh": zh, "name_en": en,
            "samples": samples.len(),
            "availability_pct": availability,
            "latency": latency_stats(samples.iter().filter_map(|p| p.latency_ms).collect()),
            "latest": latest.map(|l| json!({
                "probed_at": l.probed_at, "status": l.status, "grade": l.grade,
                "latency_ms": l.latency_ms, "freshness": l.freshness,
                "data_time": l.data_time, "data_age_secs": l.data_age_secs,
                "error": l.error,
            })),
        }));
    }
    let judged_all: Vec<&Probe> = history.iter().filter(|p| p.status.is_some()).collect();
    let ok_all = judged_all.iter().filter(|p| matches!(p.status, Some(200..=299))).count();
    let quota = {
        let mut q = state.quota.lock().unwrap();
        q.roll_day(&today_taipei(now));
        let daily_limit: u64 = std::env::var("TDX_DAILY_LIMIT").ok()
            .and_then(|s| s.parse().ok()).unwrap_or(0);
        let pct = if daily_limit == 0 { None }
            else { Some(q.calls_today as f64 * 100.0 / daily_limit as f64) };
        json!({
            "day": q.day, "calls_today": q.calls_today,
            "token_calls_today": q.token_calls_today,
            "calls_last_minute": q.calls_last_minute(now),
            "calls_by_endpoint": q.calls_by_endpoint,
            "daily_limit_user_set": daily_limit,
            "usage_pct_of_user_limit": pct,
            "alert": match pct { None => "unknown", Some(p) if p >= 100.0 => "exceeded",
                Some(p) if p >= 80.0 => "warning", Some(_) => "ok" },
            "note_zh": "本機呼叫計數，非 TDX 官方剩餘配額",
            "note_en": "Local call counts, not official remaining TDX quota",
        })
    };
    Json(json!({
        "generated_at": now,
        "sample_period": sample_period(&history),
        "overall": {
            "endpoints_total": ENDPOINTS.len(),
            "availability_pct": if judged_all.is_empty() { None }
                else { Some(ok_all as f64 * 100.0 / judged_all.len() as f64) },
            "latency": latency_stats(history.iter().filter_map(|p| p.latency_ms).collect()),
            "latest_grade_counts": latest_grades,
            "latest_freshness_counts": latest_fresh,
        },
        "endpoints": endpoints,
        "quota": quota,
        "disclaimer_zh": "非官方工具；可用率為本機樣本非官方 SLA，配額為本機計數非官方剩餘，無法判讀不代表正常",
        "disclaimer_en": "Unofficial tool; availability is a local sample, not an official SLA; quota is a local count, not official remaining quota; unknown never means ok",
    }))
}

async fn healthz() -> Json<Value> {
    Json(json!({ "status": "ok", "service": "taiwan-tdx-status", "version": env!("CARGO_PKG_VERSION") }))
}

async fn index() -> Html<&'static str> { Html(INDEX) }


// ---- Batch B flagship rollout: local AI gate + evidence ----
fn ai_gate_b() -> &'static std::sync::atomic::AtomicBool {
    static GATE: std::sync::OnceLock<std::sync::atomic::AtomicBool> = std::sync::OnceLock::new();
    GATE.get_or_init(|| std::sync::atomic::AtomicBool::new(
        std::env::var("AI_ENABLED").map(|v| v.trim() != "0").unwrap_or(true)))
}
fn ai_enabled_b() -> bool { ai_gate_b().load(std::sync::atomic::Ordering::Relaxed) }
async fn ai_status_h() -> axum::Json<serde_json::Value> {
    axum::Json(ai_feature::status(ai_enabled_b(), "127.0.0.1:11434"))
}
async fn ai_start_h() -> axum::Json<serde_json::Value> {
    ai_gate_b().store(true, std::sync::atomic::Ordering::Relaxed);
    axum::Json(ai_feature::status(ai_enabled_b(), "127.0.0.1:11434"))
}
async fn ai_stop_h() -> axum::Json<serde_json::Value> {
    ai_gate_b().store(false, std::sync::atomic::Ordering::Relaxed);
    axum::Json(ai_feature::status(false, "127.0.0.1:11434"))
}
async fn ai_task_h(axum::Json(req): axum::Json<serde_json::Value>) -> axum::Json<serde_json::Value> {
    let enabled = ai_enabled_b();
    axum::Json(tokio::task::spawn_blocking(move || {
        ai_feature::run_task(enabled, &req, "TDX API availability from local samples (not SLA); no key or failure is cannot_judge", "127.0.0.1:11434")
    }).await.unwrap_or_else(|_| serde_json::json!({"status":"cannot_judge","cannot_judge":true,"reason":"task_panicked"})))
}
async fn evidence_h() -> axum::Json<serde_json::Value> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs()).unwrap_or(0);
    axum::Json(serde_json::json!({
        "service": "taiwan-tdx-status",
        "evidence_status": "partial",
        "provenance_zh": "資料來源清單見 README.md 與 docs/API.md；本服務未儲存逐筆來源紀錄，未記錄者為 cannot_judge，不代表安全/正常/合格",
        "provenance_en": "Sources are listed in README.md and docs/API.md; per-record provenance is not stored by this service and unrecorded provenance is cannot_judge, never safe",
        "per_record_provenance": "cannot_judge",
        "ai_status_endpoint": "/api/ai/status",
        "generated_at_unix": now
    }))
}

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
        .route("/api/ai/status", axum::routing::get(ai_status_h))
        .route("/api/ai/start", axum::routing::post(ai_start_h))
        .route("/api/ai/stop", axum::routing::post(ai_stop_h))
        .route("/api/ai/task", axum::routing::post(ai_task_h))
        .route("/api/evidence", axum::routing::get(evidence_h))
        .route("/healthz", get(healthz))
        .route("/api/status", get(api_status))
        .route("/api/probe", post(api_probe))
        .route("/api/history", get(api_history))
        .route("/api/quota", get(api_quota))
        .route("/api/endpoints", get(api_endpoints))
        .route("/api/export.csv", get(api_export_csv))
        .route("/api/timeseries", get(api_timeseries_catalog))
        .route("/api/timeseries/{series}", get(api_timeseries_one))
        .route("/api/indicators", get(api_indicators))
        .layer(axum::middleware::from_fn(move |req: axum::extract::Request, next: axum::middleware::Next| {
            let st = activity_state.clone();
            async move {
                *st.last_activity.lock().unwrap() = Instant::now();
                next.run(req).await
            }
        }))
        .with_state(state.clone());

    // systemd socket activation (fd 3) or direct bind 127.0.0.1:8927
    let addr = service_core::bind_from_env(8927);
    let listener = match service_core::runtime::make_listener(&addr).await {
        Ok(v) => v,
        Err(e) => { eprintln!("error: cannot bind {addr}: {e} (address already in use or invalid; set PORT or BIND_ADDR to a free address)"); std::process::exit(1); }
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
    fn probe(id: &str, t: i64, status: Option<u16>, lat: Option<u64>) -> Probe {
        Probe { id: id.into(), name_zh: id.into(), name_en: id.into(), path: "/x".into(),
            status, latency_ms: lat, grade: grade(status, lat).into(), items: None,
            data_time: None, data_age_secs: Some(60), freshness: "fresh".into(),
            error: None, probed_at: t }
    }

    #[test]
    fn timeseries_per_endpoint_and_overall() {
        let h = vec![
            probe("bus_eta_taipei", 100, Some(200), Some(200)),
            probe("rail_tra_station", 100, Some(500), Some(400)),
            probe("bus_eta_taipei", 200, None, None),
            probe("rail_tra_station", 200, Some(200), Some(100)),
        ];
        let lat = series_points(&h, "latency_ms.bus_eta_taipei").unwrap();
        assert_eq!(lat, vec![(100, Some(200.0)), (200, None)]);
        let ok = series_points(&h, "ok.rail_tra_station").unwrap();
        assert_eq!(ok, vec![(100, Some(0.0)), (200, Some(1.0))]);
        let avail = series_points(&h, "availability_pct").unwrap();
        assert_eq!(avail, vec![(100, Some(50.0)), (200, Some(100.0))]);
        let avg = series_points(&h, "avg_latency_ms").unwrap();
        assert_eq!(avg[0], (100, Some(300.0)));
        assert!(series_points(&h, "nope").is_none());
        assert!(series_points(&h, "latency_ms.nope").is_none());
        assert!(series_points(&[], "availability_pct").unwrap().is_empty());
        assert_eq!(series_catalog().len(), 3 + ENDPOINTS.len() * 3);
    }

    #[test]
    fn percentile_and_latency_grade() {
        assert_eq!(percentile(&[], 95.0), None);
        assert_eq!(percentile(&[10, 20, 30, 40], 50.0), Some(20));
        assert_eq!(percentile(&[10, 20, 30, 40], 95.0), Some(40));
        assert_eq!(latency_stats(vec![])["grade"], "unknown");
        assert_eq!(latency_stats(vec![100, 300])["avg_ms"], 200);
        assert_eq!(latency_stats(vec![5000])["grade"], "very_slow");
    }
}
