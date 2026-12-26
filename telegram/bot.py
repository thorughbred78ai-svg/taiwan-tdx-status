#!/usr/bin/env python3
"""taiwan-tdx-status Telegram query/push example. Creator: HHHuang. MIT.

Token only from TELEGRAM_BOT_TOKEN env; chat whitelist TELEGRAM_ALLOWED_CHAT_IDS.
Commands: /status /quota /probe /subscribe /id
Subscription push: polls /api/status, notifies on grade change to non-ok
(deduped, baseline at subscribe time, no backfill). Not connected by default;
run with your own BotFather token to verify.
"""
import json, os, sys, time, urllib.request

BASE = os.environ.get("TDX_STATUS_BASE", "http://127.0.0.1:8927")
STATE = os.path.join(os.path.dirname(__file__), ".state.json")


def api(path, method="GET"):
    req = urllib.request.Request(BASE + path, method=method)
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)


def fmt_status(j):
    s = j["summary"]
    lines = [f"TDX 狀態：正常 {s['endpoints_ok']}/{s['endpoints_total']}，"
             f"平均延遲 {s.get('avg_latency_ms')} ms"]
    for p in j["endpoints"]:
        lines.append(f"- {p['name_zh']}: {p['grade']} ({p.get('status')}, "
                     f"{p.get('latency_ms')} ms, 新鮮度 {p['freshness']})")
    lines.append("無法判讀不代表正常；非官方工具。")
    return "\n".join(lines)


def fmt_quota(j):
    return (f"本機呼叫：今日 {j['calls_today']} 次，近一分鐘 {j['calls_last_minute']} 次，"
            f"警示 {j['alert']}（本機計數，非官方剩餘配額）")


def load_state():
    try:
        return json.load(open(STATE))
    except Exception:
        return {"subs": {}, "last_grades": {}}


def save_state(st):
    json.dump(st, open(STATE, "w"))


def check_anomalies(st):
    """Return list of anomaly messages for grade changes to non-ok."""
    j = api("/api/status")
    msgs = []
    for p in j["endpoints"]:
        prev = st["last_grades"].get(p["id"])
        if prev is not None and prev in ("ok", "slow") and p["grade"] not in ("ok", "slow"):
            msgs.append(f"⚠ TDX 異常：{p['name_zh']} {prev} → {p['grade']} "
                        f"(HTTP {p.get('status')})")
        st["last_grades"][p["id"]] = p["grade"]
    return msgs


def tg(token, method, payload):
    req = urllib.request.Request(
        f"https://api.telegram.org/bot{token}/{method}",
        data=json.dumps(payload).encode(),
        headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)


def main():
    if "--self-test" in sys.argv:
        assert "無法判讀" in fmt_status({"summary": {"endpoints_ok": 0, "endpoints_total": 1,
            "avg_latency_ms": None}, "endpoints": [{"name_zh": "x", "grade": "unknown",
            "status": None, "latency_ms": None, "freshness": "unknown"}]})
        print("self-test ok"); return
    if "--dry-run" in sys.argv:
        print(fmt_status(api("/api/status")))
        print(fmt_quota(api("/api/quota")))
        return
    token = os.environ.get("TELEGRAM_BOT_TOKEN", "")
    allowed = {x.strip() for x in os.environ.get("TELEGRAM_ALLOWED_CHAT_IDS", "").split(",") if x.strip()}
    if not token:
        sys.exit("Set TELEGRAM_BOT_TOKEN (env only, never commit)")
    st = load_state()
    offset = 0
    last_check = 0
    while True:
        try:
            updates = tg(token, "getUpdates", {"offset": offset, "timeout": 25}).get("result", [])
            for u in updates:
                offset = u["update_id"] + 1
                msg = u.get("message") or {}
                chat = str((msg.get("chat") or {}).get("id", ""))
                text = (msg.get("text") or "").strip()
                if chat not in allowed:
                    if text.startswith("/id"):
                        tg(token, "sendMessage", {"chat_id": chat, "text": f"chat_id={chat}"})
                    continue
                if text.startswith("/status"):
                    reply = fmt_status(api("/api/status"))
                elif text.startswith("/quota"):
                    reply = fmt_quota(api("/api/quota"))
                elif text.startswith("/probe"):
                    reply = fmt_status(api("/api/probe", "POST"))
                elif text.startswith("/subscribe"):
                    st["subs"][chat] = True
                    check_anomalies(st)  # baseline, no backfill
                    save_state(st)
                    reply = "已訂閱 TDX 異常推播（狀態轉差時通知）。"
                elif text.startswith("/id"):
                    reply = f"chat_id={chat}"
                else:
                    reply = "指令：/status /quota /probe /subscribe /id"
                tg(token, "sendMessage", {"chat_id": chat, "text": reply})
            if time.time() - last_check > 300 and st["subs"]:
                last_check = time.time()
                for m in check_anomalies(st):
                    for chat in st["subs"]:
                        tg(token, "sendMessage", {"chat_id": chat, "text": m})
                save_state(st)
        except Exception as e:
            print("error:", e, file=sys.stderr)
            time.sleep(5)


if __name__ == "__main__":
    main()
