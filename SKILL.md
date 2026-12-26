---
name: taiwan-tdx-status
description: Check Taiwan MOTC TDX API availability, latency, local quota usage and data freshness. Use when a TDX integration fails and you must tell whether TDX or the local app is at fault.
---

# Taiwan TDX API Status Monitor / 台灣 TDX API 狀態監控

Creator: HHHuang. License: MIT. Unofficial tool.

## Start
```bash
export TDX_CLIENT_ID=... TDX_CLIENT_SECRET=...  # user-supplied, never commit
cargo run --release  # http://127.0.0.1:8927
```

## API (see docs/API.md)
- `GET /api/status` cached probe summary + endpoints
- `POST /api/probe` force a fresh probe (counts toward local quota)
- `GET /api/history`, `GET /api/quota`, `GET /api/endpoints`, `GET /api/export.csv`

```bash
curl -s http://127.0.0.1:8927/api/status
```

## Limits / 安全
- Unknown is never OK; no key means cannot judge.
- Availability is local-sample based, not an official SLA.
- Quota is local counting, not official remaining quota.
- Keys come from env vars only; never paste keys into chat or repos.
- Binds 127.0.0.1, no login; write/probe actions need user confirmation.
