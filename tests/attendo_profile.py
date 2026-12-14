"""Offline Attendo fixtures. Run with python3 -I tests/attendo_profile.py."""
from datetime import date
import json
from pathlib import Path
import runpy
import unittest

helper = runpy.run_path(str(Path(__file__).resolve().parents[1] / "src/app/attendo/profile.py"))
summary, trusted = helper["summary"], helper["trusted"]
landed = helper["landed_after_sign_in"]
TODAY = date(2026, 12, 13)


def page(periods, **extra):
    data = json.dumps({"todayHoursEstimation": "03:42", "todayHours": None, "periods": periods, **extra})
    scripts = ("<script>self.__next_f.push(" + json.dumps([1, chunk]) + ");</script>"
               for chunk in (data[:98], data[98:]))
    return "".join(scripts) + "<p>Attendance target <b>30h</b> per counted-day period</p>"


class ProfileTests(unittest.TestCase):
    def test_odd_optional_fields_keep_the_profile(self):
        current = {"weekStart": "2026-12-09", "weekEnd": "2026-12-15", "total": 5,
                   "daily": [{"date": "2026-12-09", "hours": 5, "counted": True}]}
        data = json.dumps({"todayHoursEstimation": "25:00", "todayHours": 25, "periods": [current]})
        page = ("<script>self.__next_f.push(" + json.dumps([1, data]) + ");</script>"
                "<p>Attendance target 200h per counted-day period</p>")
        head = summary(page, TODAY).splitlines()[0].split()
        self.assertEqual(head[2], "18000")
        self.assertEqual(head[3], "0")

    def test_after_sign_in_other_attendo_pages_lead_to_the_profile(self):
        self.assertTrue(landed("https://attendo.1337.ma/"))
        self.assertTrue(landed("https://attendo.1337.ma/students/dashboard"))
        self.assertFalse(landed("https://attendo.1337.ma/students/profile"))
        self.assertFalse(landed("https://attendo.1337.ma/login?next=/students/profile"))
        self.assertFalse(landed("https://attendo.1337.ma/api/auth/callback/42"))
        self.assertFalse(landed("https://auth.42.fr/"))
        self.assertFalse(landed("http://attendo.1337.ma/"))

    def test_chunked_data_freeze_and_previous(self):
        current = {"weekStart": "2026-12-09T00:00:00Z", "weekEnd": "2026-12-15", "total": 5.5,
                   "daily": [{"date": "2026-12-09", "hoursLogged": 5.5, "counted": True},
                             {"date": "2026-12-10", "hours": 1, "counted": False}]}
        old = {"weekStart": "2026-12-02", "weekEnd": "2026-12-08", "total": 32, "daily": []}
        self.assertEqual(summary(page([current, old, dict(current, daily=[])]), TODAY).splitlines()[0],
                         "2026-12-09 2026-12-15 19800 108000 115200 13320 1 1 19800 0 0 0 0 0 0 - ?")

    def test_yesterday_and_previous_days_keep_independent_flags(self):
        old = {"weekStart": "2026-12-01", "weekEnd": "2026-12-07", "total": 31,
               "daily": [{"date": "2026-12-06", "hoursLogged": 0, "counted": True,
                          "isSponsored": True, "meals": ["Breakfast", "Lunch"]}]}
        current = {"weekStart": "2026-12-08", "weekEnd": "2026-12-16", "total": 4,
                   "daily": [{"date": "2026-12-12", "hours": 1.5, "counted": False,
                              "sponsored": False, "canCount": True, "hasEaten": False},
                             {"date": "2026-12-11", "hours": 4, "counted": True},
                             {"date": "2026-12-13", "hours": 2, "meals": ["Unpublished"]}]}
        rows = summary(page([old, current]), TODAY).splitlines()
        self.assertEqual(rows[0].split()[2:5], ["14400", "108000", "111600"])
        self.assertEqual(rows[1:], ["2026-12-13", "2026-12-12 5400 0 0 1 No meal",
                                    "2026-12-11 14400 1 ? ? —",
                                    "2026-12-06 0 1 1 ? Breakfast · Lunch"])
        current["daily"][0].update(counted=True, canCount=False)
        refreshed = summary(page([old, current]), TODAY).splitlines()
        self.assertEqual(refreshed[0].split()[7], "2")
        self.assertEqual(refreshed[2], "2026-12-12 5400 1 0 0 No meal")

    def test_meal_logs_without_attendance_do_not_imply_counted(self):
        period = {"weekStart": "2026-12-08", "weekEnd": "2026-12-14", "total": 0, "daily": []}
        records = [{"date": "2026-12-12", "mealType": "Lunch", "dish": "Couscous"},
                   {"date": "2026-12-12", "mealType": "Dinner", "taken": False},
                   {"date": "2026-12-12", "mealType": "Lunch", "dish": "Couscous"},
                   {"date": "2026-12-13", "mealType": "Breakfast"},
                   {"date": "2026-11-28", "mealType": "Lunch"}]
        self.assertEqual(summary(page([period], mealHistory=records), TODAY).splitlines()[2:],
                         ["2026-12-12 -1 ? ? ? Couscous"])

    def test_empty_unknown_and_false_are_different(self):
        period = {"weekStart": "2026-12-08", "weekEnd": "2026-12-14", "total": 0,
                  "daily": [{"date": "2026-12-12", "hours": None, "counted": False, "meals": []},
                            {"date": "2026-12-10", "hours": 0, "counted": "false",
                             "sponsored": "false", "hadMeal": False}]}
        self.assertEqual(summary(page([period]), TODAY).splitlines()[2:],
                         ["2026-12-12 -1 0 ? ? —", "2026-12-10 0 ? ? ? No meal"])

    def test_completed_period_rolls_over(self):
        old = {"weekStart": "2026-12-02", "weekEnd": "2026-12-08", "total": 28,
               "daily": [{"date": f"2026-12-{day:02}", "hours": 4, "counted": True} for day in range(2, 9)]}
        # The next period starts the day after the last one ended: no
        # week is made up for it.
        self.assertTrue(summary(page([old]), TODAY).startswith("2026-12-09 2026-12-12 0 108000 100800 "))
        later = date(2026, 12, 30)
        self.assertTrue(summary(page([old]), later).startswith("2026-12-09 2026-12-29 0 "))

    def test_month_totals_keep_recent_meals_and_prefer_recorded_today(self):
        period = {"weekStart": "2026-12-01", "weekEnd": "2026-12-31", "total": 5,
                  "daily": [{"date": f"2026-12-{day:02}", "hours": 5, "counted": day == 1,
                             "sponsored": True, "meals": ["x" * 36, "y" * 36, "z" * 36]}
                            for day in range(1, 32)]}
        data = summary(page([period]), date(2026, 12, 31))
        self.assertLess(len(data.encode()) + 32, 4096)
        rows = data.splitlines()
        self.assertEqual(rows[0].split()[5:7], ["18000", "0"])
        self.assertEqual(len(rows), 32)
        self.assertIn("xxxxx", rows[15])
        self.assertEqual(rows[-1], "2026-12-01 18000 1 ? ? —")

    def test_today_s_own_row_is_sent_with_its_flag(self):
        period = {"weekStart": "2026-12-09", "weekEnd": "2026-12-13", "total": 9,
                  "daily": [{"date": "2026-12-12", "hours": 6, "counted": True},
                            {"date": "2026-12-13", "hours": 3, "counted": True}]}
        head = summary(page([period]), TODAY).splitlines()[0].split()
        self.assertEqual(head[-2:], ["10800", "1"])
        period["daily"][1].update(counted=False)
        self.assertEqual(summary(page([period]), TODAY).splitlines()[0].split()[-2:], ["10800", "0"])
        period["daily"].pop()
        self.assertEqual(summary(page([period]), TODAY).splitlines()[0].split()[-2:], ["-", "?"])

    def test_unclosed_scripts_are_read_quickly(self):
        import time
        start = time.monotonic()
        with self.assertRaises(ValueError):
            summary("<script>" * 200_000, TODAY)
        self.assertLess(time.monotonic() - start, 2)
        doc = "<SCRIPT type=x>self.__next_f.push(" + json.dumps([1, "a"]) + ")</SCRIPT><script>b</script>"
        self.assertEqual(list(helper["scripts"](doc)),
                         ["self.__next_f.push(" + json.dumps([1, "a"]) + ")", "b"])

    def test_missing_data_not_zero(self):
        for body in ("<title>Sign in</title>", page([]), page([{"weekStart": "bogus"}])):
            with self.assertRaises(ValueError):
                summary(body, TODAY)

    def test_automatic_blank_document_only_during_42_login(self):
        allowed = helper["navigation_allowed"]
        auth = "https://auth.42.fr/login"
        self.assertTrue(allowed("about:blank", auth, True, False))
        self.assertFalse(trusted("about:blank", True))
        self.assertFalse(allowed("about:blank", auth, False, False))
        self.assertFalse(allowed("about:blank", auth, True, True))
        for current in (None, helper["PROFILE"], "http://auth.42.fr", "https://auth.42.fr:444",
                        "https://auth.42.fr.invalid", "https://user@auth.42.fr"):
            self.assertFalse(allowed("about:blank", current, True, False), current)
        for uri in ("about:blank#test", "about:config", "file:///tmp/", "https://unrelated.invalid"):
            self.assertFalse(allowed(uri, auth, True, False), uri)

    def test_redirect_cancellations_are_distinct_from_network_errors(self):
        try:
            import gi
            try:
                gi.require_version("WebKit2", "4.1")
            except ValueError:
                gi.require_version("WebKit2", "4.0")
            from gi.repository import GLib, WebKit2
        except (ImportError, ValueError):
            self.skipTest("WebKit2GTK unavailable")
        network, policy = WebKit2.NetworkError, WebKit2.PolicyError
        for domain, code, expected in (
            (network, network.CANCELLED, True),
            (policy, policy.FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE, True),
            (network, network.FAILED, False),
            (policy, policy.CANNOT_SHOW_URI, False),
        ):
            error = GLib.Error.new_literal(domain.quark(), "test", int(code))
            self.assertEqual(helper["interrupted"](error, WebKit2), expected)

    def test_login_origins(self):
        self.assertTrue(trusted(helper["PROFILE"], False))
        self.assertTrue(trusted("https://auth.42.fr/login", True))
        self.assertFalse(trusted("https://auth.42.fr/login", False))
        # The sites 42's sign-in goes through, and nothing else of theirs.
        for url in ("https://api.intra.42.fr/oauth", "https://profile.intra.42.fr/", "https://intra.42.fr/"):
            self.assertTrue(trusted(url, True), url)
        for url in ("https://projects.42.fr/", "https://42.fr/", "https://shop.1337.ma/", "https://1337.ma/"):
            self.assertFalse(trusted(url, True), url)
        for url in ("http://attendo.1337.ma", "https://attendo.1337.ma.invalid", "https://bad@attendo.1337.ma", "file:///tmp/", "https://attendo.1337.ma:8888/"):
            self.assertFalse(trusted(url, True))

    def test_blocked_origin_never_leaks_paths_queries_or_credentials(self):
        origin = helper["blocked_origin"]
        self.assertEqual(origin("https://user:secret@evil.example/cb?token=abc#frag"), "evil.example")
        self.assertEqual(origin("http://attendo.1337.ma/students/profile?x=1"), "http:attendo.1337.ma")
        self.assertEqual(origin("https://attendo.1337.ma:8443/login?code=123"), "attendo.1337.ma:8443")
        self.assertEqual(origin("file:///home/student/.ssh/id_rsa"), "file")
        self.assertEqual(origin("javascript:alert(document.cookie)"), "javascript")
        self.assertEqual(origin("data:text/html,secret"), "data")
        self.assertEqual(origin("https://bad\nhost.example/secret"), "invalid")
        self.assertEqual(origin("https://" + "a" * 65 + ".example/secret"), "https")
        self.assertEqual(origin(""), "unknown")

    def test_summary_error_codes_and_estimation_seconds(self):
        with self.assertRaises(ValueError) as empty_err:
            summary(page([]), TODAY)
        self.assertEqual(empty_err.exception.args[0], "empty")

        too_many = {"weekStart": "2026-12-01", "weekEnd": "2026-12-15", "total": 8,
                    "daily": [{"date": f"2026-12-{day:02}", "hours": 1, "counted": True}
                              for day in range(1, 9)]}
        with self.assertRaises(ValueError) as count_err:
            summary(page([too_many]), TODAY)
        self.assertEqual(count_err.exception.args[0], "counted")

        current = {"weekStart": "2026-12-09", "weekEnd": "2026-12-15", "total": 4,
                   "daily": [{"date": "2026-12-12", "hours": 4, "counted": True}]}
        data = json.dumps({"todayHoursEstimation": "03:42:15", "todayHours": None, "periods": [current]})
        doc = "<script>self.__next_f.push(" + json.dumps([1, data]) + ");</script>"
        self.assertEqual(summary(doc, TODAY).splitlines()[0].split()[5:7], ["13320", "1"])


if __name__ == "__main__":
    unittest.main()
