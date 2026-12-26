# Telegram 範例 / Telegram example

查詢與異常推播範例，未預先連接 Telegram；以自己的 BotFather token 啟動驗證。
Query/push example, not pre-connected; run with your own BotFather token.

```bash
export TELEGRAM_BOT_TOKEN=...            # env only, never commit
export TELEGRAM_ALLOWED_CHAT_IDS=123456  # whitelist; unauthorized only /id
python3 telegram/bot.py --dry-run        # test against local API
python3 telegram/bot.py
```

指令 / Commands: `/status` `/quota` `/probe` `/subscribe` `/id`
訂閱推播：狀態由正常轉差時通知，去重、訂閱時建立基準不補送舊訊息。
Push: notify on grade change to non-ok, deduped, baseline at subscribe.
