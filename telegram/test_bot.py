import unittest, bot
class T(unittest.TestCase):
    def test_fmt_unknown(self):
        s=bot.fmt_status({"summary":{"endpoints_ok":0,"endpoints_total":1,"avg_latency_ms":None},
          "endpoints":[{"name_zh":"x","grade":"unknown","status":None,"latency_ms":None,"freshness":"unknown"}]})
        self.assertIn("unknown",s)
    def test_quota(self):
        self.assertIn("非官方",bot.fmt_quota({"calls_today":1,"calls_last_minute":0,"alert":"unknown"}))
    def test_anomaly_dedupe(self):
        st={"subs":{},"last_grades":{"a":"ok"}}
        bot.api=lambda path,method="GET":{"endpoints":[{"id":"a","name_zh":"A","grade":"upstream_error","status":500}]}
        self.assertEqual(len(bot.check_anomalies(st)),1)
        self.assertEqual(len(bot.check_anomalies(st)),0)
if __name__=="__main__": unittest.main()
