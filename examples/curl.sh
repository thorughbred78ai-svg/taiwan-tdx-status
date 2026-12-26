#!/bin/sh
# taiwan-tdx-status examples (localhost)
curl -s http://127.0.0.1:8927/healthz
curl -s http://127.0.0.1:8927/api/status
curl -s http://127.0.0.1:8927/api/quota
# curl -s -X POST http://127.0.0.1:8927/api/probe
