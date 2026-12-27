# MCP — taiwan-tdx-status

本專案**未內建 MCP Server**；AI Agent 請用 `SKILL.md` + REST API（見 `docs/API.md`），
或以通用 HTTP-to-MCP wrapper 對應下列工具（範例未隨專案出貨測試）：

| Suggested tool | HTTP |
|---|---|
| `tdx_status` | `GET /api/status` |
| `tdx_probe` | `POST /api/probe`（需使用者確認，會消耗配額） |
| `tdx_quota` | `GET /api/quota` |
| `tdx_history` | `GET /api/history` |
| `tdx_timeseries` | `GET /api/timeseries` + `/api/timeseries/{series}`（本機樣本歷線，非官方 SLA） |
| `tdx_indicators` | `GET /api/indicators`（指標儀表板） |

This project has **no built-in MCP server**; use SKILL.md + REST, or wrap the
endpoints above with a generic HTTP-to-MCP wrapper (example not shipped/tested).
