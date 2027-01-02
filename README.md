# Taiwan TDX Status — Is the transport API actually up?

> **Pain point:** Apps break silently when TDX degrades. This monitors availability, latency, quota and data freshness for Taiwan's transport data platform.

[English](#english) | [繁體中文](#zh-tw)

**One-line install:** `git clone https://github.com/thorughbred78ai-svg/taiwan-tdx-status && cd taiwan-tdx-status && cargo run --release → http://127.0.0.1:8927`

![screenshot](docs/screenshot.png)

**Ecosystem:** [Taiwan GIS AI](https://github.com/thorughbred78ai-svg/taiwan-gis-ai) · [Gov Data MCP](https://github.com/thorughbred78ai-svg/taiwan-gov-data-mcp) · [Showcase](https://thorughbred78ai-svg.github.io/)

---

<a id="zh-tw"></a>

# 台灣 TDX API 狀態監控平台 / Taiwan TDX API Status Monitor

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-axum-orange.svg)](https://www.rust-lang.org/)
[![Creator](https://img.shields.io/badge/Creator-HHHuang-blue.svg)](https://github.com/thorughbred78ai-svg)

[繁體中文](#繁體中文) | [English](#english)

![screenshot](docs/screenshot.png)

## 繁體中文

是我壞了，還是 TDX 壞了？本平台探測交通部 TDX 多個 endpoint 的可用率、延遲、
狀態分級、本機配額用量與資料新鮮度，協助開發者快速定位問題。

### 功能
- 多 endpoint 探測（公車路線/ETA、自行車站點/即時、停車即時、充電樁即時、台鐵、桃園捷運），`$top=1` 最小流量
- 狀態分級：正常／偏慢／很慢／金鑰錯誤／配額限制／TDX 錯誤／無法判讀（無法判讀不標正常）
- 時間序列歷線（`/api/timeseries` 目錄＋查詢＋`.csv`，圖表 UI 可切換 27 條序列：每輪可用率/平均延遲/新鮮數＋各 endpoint 延遲/可用/資料年齡）與指標儀表板（`/api/indicators`＋UI 面板：各 endpoint 可用率、平均/p50/p95 延遲分級、最新新鮮度、配額本機計數）；皆僅來自本機探測樣本（上限 500 筆，標示樣本期間），可用率非官方 SLA、配額非官方剩餘，無樣本不假造歷史
- 歷史 CSV 匯出
- 配額用量監控：本機呼叫計數、每分鐘頻率、使用者自訂每日上限警示
- 資料新鮮度檢查：依資料 UpdateTime 判讀新鮮／陳舊／無法判讀
- 異常 Telegram 推播範例（`telegram/`）、AI Agent SKILL/API/MCP 說明

### 快速開始
```bash
# 金鑰只放本機環境變數，勿入 repo、勿經聊天
export TDX_CLIENT_ID=你的ClientID
export TDX_CLIENT_SECRET=你的ClientSecret
export TDX_DAILY_LIMIT=0   # 依訂閱方案自訂每日上限，0=不判讀
cargo run --release        # http://127.0.0.1:8927
```
或下載 Release binary 後以相同環境變數執行。systemd socket activation 範例見 `systemd/`。

### 誠實邊界
- 非官方工具，正式狀態以 [TDX 官方監控](https://tdx.transportdata.tw/api-service/monitorUptimerobot) 為準
- 可用率為本機探測樣本，非 TDX 官方 SLA；無金鑰/探測失敗一律「無法判讀」
- 配額為本機計數，非官方剩餘配額；金鑰不儲存、不記錄、不外傳至 TDX 以外
- 本機 127.0.0.1 無登入，勿直接公開至網際網路

Creator: HHHuang。相關專案見 [台灣水資源開放系列](https://github.com/thorughbred78ai-svg/taiwan-water-open-series)。

## English

Is it me, or is TDX down? This platform probes multiple MOTC TDX endpoints for
availability, latency, status grading, local quota usage and data freshness.

### Features
- Multi-endpoint probes (bus routes/ETA, bike stations/availability, parking,
  EV connectors, TRA, Taoyuan Metro) with minimal `$top=1` traffic
- Status grading: OK / slow / very slow / auth error / rate limited / TDX error /
  unknown (unknown is never shown as OK)
- Time-series history (`/api/timeseries` catalog + query + `.csv`; chart UI switches among 27 series: per-round availability/avg latency/fresh count plus per-endpoint latency/availability/data age) and an indicator dashboard (`/api/indicators` + UI panel: per-endpoint availability, avg/p50/p95 latency grade, latest freshness, local quota counts); all from local probe samples only (cap 500, sample period shown) — availability is not an official SLA, quota is not official remaining quota, and history is never fabricated
- History CSV export
- Quota monitoring: local call counts, per-minute rate, user-set daily limit alerts
- Data freshness from upstream UpdateTime: fresh / stale / unknown
- Telegram anomaly-push example (`telegram/`), AI Agent SKILL/API/MCP docs

### Quick start
```bash
export TDX_CLIENT_ID=your-client-id
export TDX_CLIENT_SECRET=your-client-secret
export TDX_DAILY_LIMIT=0   # set per your subscription plan; 0 = no judgement
cargo run --release        # http://127.0.0.1:8927
```

### Honest limits
- Unofficial tool; [official TDX monitoring](https://tdx.transportdata.tw/api-service/monitorUptimerobot) prevails
- Availability is from local probe samples, not an official SLA; no key or a
  failed probe is always "unknown", never OK
- Quota figures are local counts, not official remaining quota; keys are never
  stored, logged, or sent anywhere except TDX
- Binds 127.0.0.1 with no login; do not expose directly to the internet

Creator: HHHuang. See also the [Taiwan Water Open Series](https://github.com/thorughbred78ai-svg/taiwan-water-open-series).

## Bind address / 綁定位址

By default the server binds `127.0.0.1` on its default port. Set `PORT` to change the port, or `BIND_ADDR=host:port` to override the full bind address (e.g. `BIND_ADDR=127.0.0.1:9000`). If the address is already in use, the program prints an error and exits non-zero. Binding a non-loopback address exposes the service to your network — do so only intentionally.

預設綁定 `127.0.0.1` 與預設埠。可用 `PORT` 改埠，或以 `BIND_ADDR=host:port` 覆寫完整綁定位址（例如 `BIND_ADDR=127.0.0.1:9000`）。位址已被占用時，程式會印出錯誤並以非零狀態退出。綁定非 loopback 位址會將服務暴露於網路，請僅在有意為之時使用。

---

## Offline behaviour / 離線行為

- 繁體中文：本機服務與內嵌 UI 可離線開啟，但上游資料查詢需連線至官方來源（部分來源另需 API 金鑰）；斷網或來源失敗時資料無法更新、可能缺漏或過期，不得視為即時狀態或安全結論（無法判讀不等於安全）。本套未提供 service worker 離線快取。
- English: The local service and embedded UI open offline, but upstream data queries require reaching the official sources (some also need an API key); when the network or a source fails the data cannot update and may be missing or stale — never treat it as live state or a safety conclusion (cannot-judge is not safe). No service-worker offline cache is provided.

## 日夜主題／六語／本機 AI（批次 B）/ Theme, six languages, local AI

- Primer+Linear 日間／夜間切換（hh-theme-v1，附加 CSS/JS，不改原操作；地圖圖磚/canvas/狀態色維持原色，深色非全頁）。
- 六語 UI（繁中/English/日本語/한국어/Français/Deutsch，`?lang=ja|ko|fr|de`）：部分翻譯，僅主要文案，未譯處維持繁中/英文並於 UI 標示。
- 本機 AI：摘要/分類/問答/異常偵測/報告草稿，Ollama qwen 優先、信心<0.80或複雜才升級雲端（機密永不升級、無雲端金鑰 cannot_judge、高風險人工確認、負載與 90°C 溫度降載/延後、啟停閘門）。詳見 [docs/AI.md](docs/AI.md)。
- 證據：`GET /api/evidence`，未記錄逐筆來源為 cannot_judge，不代表安全。
- 離線行為見上方離線小節；主題/六語/AI 卡為本機附加資源，AI 推論需本機 Ollama，雲端升級需操作者自備金鑰（mode 600，勿入 repo）。
- 截圖缺口：`docs/screenshot.png` 為改版前畫面（未含日夜切換與 AI 卡），待實機重拍，未偽造新圖。
