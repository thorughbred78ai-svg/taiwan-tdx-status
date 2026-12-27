#!/bin/sh
# taiwan-tdx-status examples (localhost)
curl -s http://127.0.0.1:8927/healthz
curl -s http://127.0.0.1:8927/api/status
curl -s http://127.0.0.1:8927/api/quota
# curl -s -X POST http://127.0.0.1:8927/api/probe
curl -s http://127.0.0.1:8927/api/timeseries
curl -s http://127.0.0.1:8927/api/timeseries/avg_latency_ms
curl -s http://127.0.0.1:8927/api/timeseries/latency_ms.bus_eta_taipei.csv
curl -s http://127.0.0.1:8927/api/indicators
