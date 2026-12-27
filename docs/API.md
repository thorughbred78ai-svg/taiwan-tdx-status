# API — taiwan-tdx-status

Base: `http://127.0.0.1:8927` (no login, localhost only)

| Method | Path | 說明 / Description |
|---|---|---|
| GET | `/` | 雙語 UI / Bilingual UI |
| GET | `/healthz` | 健康檢查 / Health |
| GET | `/api/status` | 快取 60 秒的探測彙總與各 endpoint 狀態 / Cached probe summary |
| POST | `/api/probe` | 立即探測（計入本機配額計數）/ Force probe |
| GET | `/api/history` | 歷史探測樣本（上限 500）/ Probe history |
| GET | `/api/quota` | 本機呼叫計數與自訂上限警示 / Local quota counts |
| GET | `/api/endpoints` | 探測 endpoint 清單 / Probe list |
| GET | `/api/export.csv` | 歷史 CSV 匯出 / CSV export |
| GET | `/api/timeseries` | 歷線序列目錄（27 條）＋樣本期間 / Series catalog (27) + sample period |
| GET | `/api/timeseries/{series}` | 歷線查詢（`from`/`to` epoch、`limit`）/ Series points |
| GET | `/api/timeseries/{series}.csv` | 歷線 CSV / Series CSV |
| GET | `/api/indicators` | 指標儀表板：整體與各 endpoint 可用率、延遲 avg/p50/p95 分級、新鮮度、配額本機計數 / Indicator dashboard |

Grades: `ok|slow|very_slow|auth_error|rate_limited|upstream_error|error|unknown`.
Freshness: `fresh|recent|stale|very_stale|unknown`. Unknown never means OK/safe.

Series ids: `availability_pct`, `avg_latency_ms`, `fresh_endpoints`, and per endpoint `latency_ms.{id}`, `ok.{id}` (1/0), `data_age_secs.{id}`. All series/indicators derive only from local probe samples (cap 500, period in `sample_period`); availability is not an official SLA, quota is a local count not official remaining quota, null points mean cannot judge.
