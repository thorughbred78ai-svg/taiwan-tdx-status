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

Grades: `ok|slow|very_slow|auth_error|rate_limited|upstream_error|error|unknown`.
Freshness: `fresh|recent|stale|very_stale|unknown`. Unknown never means OK/safe.
