"""Offline Attendo fixtures. Run with python3 -I tests/attendo_profile.py."""
from datetime import date, timedelta
import json
import os
from pathlib import Path
import re
import runpy
import sys
import unittest
from unittest import mock

helper = runpy.run_path(str(Path(__file__).resolve().parents[1] / "src/app/attendo/profile.py"))
summary, trusted = helper["summary"], helper["trusted"]
landed = helper["landed_after_sign_in"]
TODAY = date(2026, 12, 13)


def page(periods, **extra):
    data = json.dumps({"todayHoursEstimation": "03:42", "todayHours": None, "periods": periods, **extra})
    scripts = ("<script>self.__next_f.push(" + json.dumps([1, chunk]) + ");</script>"
               for chunk in (data[:98], data[98:]))
    return "".join(scripts) + "<p>Attendance target <b>30h</b> per counted-day period</p>"


class FakeView:
    """WebKit's web view, as the helper uses it: the test plays its signals."""

    def __init__(self):
        self.uri, self.loading, self.stopped, self.loads, self.handlers = None, False, 0, [], {}

    def connect(self, name, handler):
        self.handlers[name] = handler

    def emit(self, name, *args):
        return self.handlers[name](self, *args)

    def load_uri(self, uri):
        self.loads.append(uri)

    def get_uri(self):
        return self.uri

    def is_loading(self):
        return self.loading

    def stop_loading(self):
        self.stopped += 1
        self.loading = False

    def get_main_resource(self):
        return getattr(self, "resource", None)

    def get_user_content_manager(self):
        if not hasattr(self, "content"):
            self.content = mock.MagicMock()
        return self.content


def decision(kind_name, uri, main=True, gesture=False):
    """A policy decision WebKit would send for `uri`."""
    d = mock.MagicMock()
    d.get_navigation_action.return_value.get_request.return_value.get_uri.return_value = uri
    d.get_navigation_action.return_value.is_user_gesture.return_value = gesture
    d.is_main_frame_main_resource.return_value = main
    d.is_mime_type_supported.return_value = True
    d.get_response.return_value.get_uri.return_value = uri
    d.get_response.return_value.get_content_length.return_value = 1000
    return d


def run_helper(mode, play, rules=True):
    """Run the helper's `login` on fake GTK and WebKit; `play(view, kinds,
    events)` sends the signals. Returns its result and the view. `rules`
    says whether WebKit accepts page_rules (view.rules is what it got)."""
    gi = mock.MagicMock()
    Gtk, GLib, WebKit2 = gi.repository.Gtk, gi.repository.GLib, gi.repository.WebKit2
    Gtk.init_check.return_value = (True, None)
    view = FakeView()
    store = WebKit2.UserContentFilterStore.new.return_value
    store.save.side_effect = lambda name, data, cancel, saved: saved(store, None)
    if not rules:
        store.save_finish.side_effect = Exception("rules refused")
    view.rules = store.save_finish.return_value
    WebKit2.WebView.new_with_context.return_value = view
    view.context = WebKit2.WebContext.new_with_website_data_manager.return_value
    Gtk.main.side_effect = lambda: play(view, WebKit2.PolicyDecisionType, WebKit2.LoadEvent)
    modules = {"gi": gi, "gi.repository": gi.repository}
    umask = os.umask(0o022)
    try:
        with mock.patch.dict(sys.modules, modules):
            return helper["login"]("/nonexistent", mode), view
    finally:
        os.umask(umask)


def content_blocked():
    """The error WebKit gives a page load page_rules refused."""
    error = mock.MagicMock()
    error.matches.side_effect = lambda domain, code: code == helper["CONTENT_BLOCKED"]
    return error


def rules_let_page(rules, uri, context="top-frame"):
    """Whether WebKit's content rules let a document load at `uri`: rules
    apply in order, and ignore-previous-rules undoes the blocks before it.
    (url-filter is matched case-insensitively from the start of the URL.)"""
    blocked = False
    for rule in rules:
        trigger = rule["trigger"]
        if ("document" in trigger["resource-type"] and context in trigger["load-context"]
                and re.match(trigger["url-filter"], uri, re.I)):
            blocked = rule["action"]["type"] == "block"
    return not blocked


def page_request_leaves(verdict, rules, uri):
    """Whether the page's own navigation to `uri` sends a request: the
    navigation policy lets it through, then page_rules (when held) do."""
    if verdict != "use" or uri.startswith("about:"):
        return False
    return rules is None or rules_let_page(rules, uri)


def finish_profile(view, events):
    """The profile finishes loading, and its page is read."""
    view.loading = False
    view.resource = mock.MagicMock()
    view.resource.get_uri.return_value = helper["PROFILE"]
    view.resource.get_data.side_effect = lambda _, read: read(view.resource, None)
    view.resource.get_data_finish.return_value = today_page().encode()
    view.emit("load-changed", events.FINISHED)


def today_page():
    today = date.today()
    current = {"weekStart": str(today - timedelta(days=1)), "weekEnd": str(today + timedelta(days=5)),
               "total": 2, "daily": [{"date": str(today - timedelta(days=1)), "hours": 2, "counted": True}]}
    return page([current])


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

    def test_the_portal_s_own_meals_list_is_read(self):
        # The shape Attendo sends: one list, a row a day, a flag a meal.
        def had(day, *meals):
            return {"date": day, **{meal: meal in meals for meal in ("breakfast", "lunch", "dinner")}}
        period = {"weekStart": "2026-12-08", "weekEnd": "2026-12-14", "total": 8,
                  "daily": [{"date": "2026-12-12", "hours": 4, "counted": True},
                            {"date": "2026-12-11", "hours": 4, "counted": False},
                            {"date": "2026-12-08", "hours": 0, "counted": False}]}
        meals = [had("2026-12-13", "lunch"), had("2026-12-12", "breakfast", "dinner"), had("2026-12-11"),
                 had("2026-12-10", "lunch"), had("2026-12-09"), had("2026-11-28", "lunch"),
                 had("2026-12-14", "lunch"),
                 {"date": "2026-12-08", "breakfast": False, "lunch": None, "dinner": False}]
        self.assertEqual(summary(page([period], meals=meals), TODAY).splitlines()[1:],
                         ["2026-12-13 meals Lunch",
                          "2026-12-12 14400 1 ? ? Breakfast · Dinner",
                          "2026-12-11 14400 0 ? ? No meal",
                          # A day off with a meal; one without (the 9th) has no row.
                          "2026-12-10 -1 ? ? ? Lunch",
                          # A meal it says nothing of: not known.
                          "2026-12-08 0 0 ? ? —"])
        meals[0] = had("2026-12-13")
        self.assertEqual(summary(page([period], meals=meals), TODAY).splitlines()[1], "2026-12-13 meals No meal")
        self.assertEqual(summary(page([period], meals=meals[1:]), TODAY).splitlines()[1], "2026-12-13")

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

    def test_frames_on_an_allowed_page_never_end_the_sign_in_or_a_refresh(self):
        decide = helper["navigation_decision"]
        profile, auth = helper["PROFILE"], "https://auth.42.fr/login"
        # WebKit asks about frames as it asks about the page, without saying
        # which: while page_rules hold the page, a captcha frame loads, in
        # either mode. Empty frames send nothing and always load.
        for frame in ("https://hcaptcha.com/checkbox", "https://challenges.cloudflare.com/x"):
            for current in (profile, auth):
                for interactive in (True, False):
                    self.assertEqual(decide(frame, current, interactive, False, True), "use", frame)
                    # Without them, nothing off the list may load.
                    self.assertEqual(decide(frame, current, interactive, False, False), "ignore", frame)
        for frame in ("about:blank", "about:srcdoc"):
            for held in (True, False):
                self.assertEqual(decide(frame, profile, False, False, held), "use", frame)
        # What no frame may load is ignored, and only said when clicked.
        for uri in ("http://ads.example/", "file:///etc/passwd", "https://u:p@evil.example/",
                    "https://evil.example:8443/", "javascript:alert(1)", "data:text/html,x"):
            for held in (True, False):
                self.assertEqual(decide(uri, auth, True, False, held), "ignore", uri)
                self.assertEqual(decide(uri, profile, False, False, held), "ignore", uri)
                self.assertEqual(decide(uri, auth, True, True, held), "tell", uri)
        self.assertEqual(decide(helper["PROFILE"], profile, False, False, False), "use")

    def test_the_page_never_requests_a_host_off_the_list(self):
        """WebKit asks the navigation policy (decide-policy NAVIGATION_ACTION)
        the same question for a link, a script, a form POST, a frame sending
        the page to _top, and a redirect (is_redirect, before following
        it). page_rules then decide, in the page's process and before any
        request, whether the page itself may load it; frames are not held."""
        decide = helper["navigation_decision"]
        profile, auth = helper["PROFILE"], "https://auth.42.fr/login"
        off_list = ("https://evil.example/collect?code=abc", "https://hcaptcha.com/x",
                    "https://attendo.1337.ma.evil.example/", "https://evil.example/https://attendo.1337.ma/",
                    "https://attendo.1337.ma@evil.example/", "https://user@attendo.1337.ma/",
                    "https://attendo.1337.ma:8443/", "https://intra.42.fr.evil.example/",
                    "https://evilintra.42.fr/", "https://shop.1337.ma/",
                    # Downgrades, of the page or by a redirect.
                    "http://attendo.1337.ma/students/profile", "http://evil.example/collect",
                    "http://auth.42.fr/login")
        for held in (True, False):
            rules = json.loads(helper["page_rules"](False)) if held else None
            sign_in = json.loads(helper["page_rules"](True)) if held else None
            for current in (profile, auth):
                for gesture in (True, False):
                    for uri in off_list:
                        for interactive, page in ((True, sign_in), (False, rules)):
                            sent = page_request_leaves(decide(uri, current, interactive, gesture, held),
                                                       page, uri)
                            self.assertFalse(sent, (uri, current, interactive, gesture, held))
                    # The sign-in's own hosts load, and a refresh's only.
                    for uri, interactive in ((profile, False), (profile, True), (auth, True),
                                             ("https://api.intra.42.fr/oauth", True),
                                             ("https://intra.42.fr/", True)):
                        page = sign_in if interactive else rules
                        sent = page_request_leaves(decide(uri, current, interactive, gesture, held),
                                                   page, uri)
                        self.assertTrue(sent, (uri, interactive, held))
                    for uri in (auth, "https://api.intra.42.fr/oauth"):
                        sent = page_request_leaves(decide(uri, current, False, gesture, held), rules, uri)
                        self.assertFalse(sent, (uri, held))

    def test_page_rules_follow_the_allow_list_and_never_hold_frames(self):
        corpus = ("https://attendo.1337.ma/", "https://attendo.1337.ma/students/profile?x=1",
                  "https://auth.42.fr/login", "https://intra.42.fr/", "https://api.intra.42.fr/oauth",
                  "https://a.b.intra.42.fr/", "https://evil.example/", "https://attendo.1337.ma.evil.example/",
                  "https://evil.example/?https://attendo.1337.ma/", "https://attendo.1337.ma@evil.example/",
                  "https://user@attendo.1337.ma/", "https://attendo.1337.ma:8443/", "https://intra.42.fr.evil/",
                  "https://evilintra.42.fr/", "https://42.fr/", "http://attendo.1337.ma/", "ftp://attendo.1337.ma/")
        for interactive in (True, False):
            rules = json.loads(helper["page_rules"](interactive))
            for uri in corpus:
                self.assertEqual(rules_let_page(rules, uri), trusted(uri, interactive), (uri, interactive))
                # Frames load whatever the navigation policy lets through.
                self.assertTrue(rules_let_page(rules, uri, context="child-frame"), uri)
            for rule in rules:
                # Only the syntax WebKit's rule compiler takes: no alternation,
                # counted repeats or character classes like \d.
                pattern = rule["trigger"]["url-filter"]
                self.assertIsNone(re.search(r"[|{}]|\\[dDwWsSbB]", pattern), pattern)
                self.assertEqual(rule["trigger"]["load-context"], ["top-frame"])

    def test_without_page_rules_frames_are_held_like_the_page(self):
        profile = helper["PROFILE"]

        def play(view, kinds, events):
            view.uri, view.loading = profile, True
            view.emit("load-changed", events.STARTED)
            refused = decision("nav", "https://hcaptcha.com/checkbox")
            self.assertTrue(view.emit("decide-policy", refused, kinds.NAVIGATION_ACTION))
            refused.ignore.assert_called_once_with()
            self.assertFalse(view.emit("decide-policy", decision("nav", "about:blank"), kinds.NAVIGATION_ACTION))
            finish_profile(view, events)

        result, view = run_helper("refresh", play, rules=False)
        self.assertEqual(result.split()[2], "7200", result)
        self.assertEqual(view.loads, [profile])
        self.assertFalse(hasattr(view, "content"))

    def test_page_rules_are_installed_before_the_profile_loads(self):
        def play(view, kinds, events):
            view.content.add_filter.assert_called_once_with(view.rules)
            self.assertEqual(view.loads, [helper["PROFILE"]])
            used = decision("nav", "https://hcaptcha.com/checkbox")
            self.assertFalse(view.emit("decide-policy", used, kinds.NAVIGATION_ACTION))

        for mode in ("sign-in", "refresh"):
            run_helper(mode, play)

    def test_a_refresh_redirected_off_the_list_names_where_it_was_sent(self):
        # page_rules refuse a redirect with an error naming the address the
        # page left; its new address came first, as the page's own.
        for target, expected in (("https://auth.42.fr/auth/realms/students-42/login", "login"),
                                 ("https://evil.example/cb?code=1", "blocked:evil.example")):
            def play(view, kinds, events):
                view.uri, view.loading = helper["PROFILE"], True
                view.emit("load-changed", events.STARTED)
                view.uri = target
                view.emit("notify::uri", None)
                view.uri = ""
                view.emit("load-failed", events.STARTED, helper["PROFILE"], content_blocked())

            result, view = run_helper("refresh", play)
            self.assertEqual(result, expected)
            self.assertEqual(view.stopped, 1)

    def test_a_refused_page_load_never_reads_as_offline(self):
        def play(view, kinds, events):
            view.uri, view.loading = helper["PROFILE"], True
            view.emit("load-changed", events.STARTED)
            view.emit("load-failed", events.STARTED, helper["PROFILE"], content_blocked())

        result, _ = run_helper("refresh", play)
        self.assertEqual(result, "blocked:unknown")

    def test_only_the_page_itself_is_held_to_the_allow_list(self):
        allowed, result = helper["main_frame_allowed"], helper["blocked_result"]
        profile, auth = helper["PROFILE"], "https://auth.42.fr/login"
        self.assertTrue(allowed(profile, profile, False))
        self.assertTrue(allowed(auth, profile, True))
        self.assertTrue(allowed("about:blank", auth, True))
        for uri in ("https://hcaptcha.com/checkbox", "about:blank", "http://attendo.1337.ma/"):
            self.assertFalse(allowed(uri, profile, False), uri)
            self.assertFalse(allowed(uri, profile, True), uri)
        # A refresh the page left: an expired session, or somewhere else.
        self.assertFalse(allowed(auth, profile, False))
        self.assertEqual(result(auth, False), "login")
        self.assertEqual(result("https://intra.42.fr/", False), "login")
        self.assertEqual(result("https://evil.example/cb?code=1", False), "blocked:evil.example")
        self.assertEqual(result("about:blank", False), "blocked:about")
        # The sign-in window says so and offers the way back instead.
        self.assertIsNone(result("https://evil.example/", True))

    def test_a_refresh_reads_the_profile_whatever_frames_it_has(self):
        profile = helper["PROFILE"]

        def play(view, kinds, events):
            view.uri, view.loading = profile, True
            view.emit("load-changed", events.STARTED)
            for frame in ("https://hcaptcha.com/checkbox", "about:blank", "http://ads.example/"):
                view.emit("decide-policy", decision("nav", frame), kinds.NAVIGATION_ACTION)
                view.emit("decide-policy", decision("resp", frame, main=False), kinds.RESPONSE)
            self.assertFalse(view.emit("decide-policy", decision("resp", profile), kinds.RESPONSE))
            view.emit("load-changed", events.COMMITTED)
            view.loading = False
            view.resource = mock.MagicMock()
            view.resource.get_uri.return_value = profile
            view.resource.get_data.side_effect = lambda _, read: read(view.resource, None)
            view.resource.get_data_finish.return_value = today_page().encode()
            view.emit("load-changed", events.FINISHED)

        result, view = run_helper("refresh", play)
        self.assertEqual(result.split()[2], "7200", result)
        self.assertEqual(view.stopped, 0)

    def test_a_refresh_sent_to_sign_in_ends_as_signed_out_at_once(self):
        def play(view, kinds, events):
            view.uri, view.loading = helper["PROFILE"], True
            view.emit("load-changed", events.STARTED)
            auth = "https://auth.42.fr/auth/realms/students-42/login"
            # WebKit can't say this is the page, not a frame: the policy lets
            # it on (page_rules refuse it before a request, for the page)...
            self.assertFalse(view.emit("decide-policy", decision("nav", auth), kinds.NAVIGATION_ACTION))
            # ...and the page's own redirect stops it.
            view.uri = auth
            view.emit("load-changed", events.REDIRECTED)

        result, view = run_helper("refresh", play)
        self.assertEqual(result, "login")
        self.assertEqual(view.stopped, 1)

    def test_a_refresh_whose_page_lands_elsewhere_is_blocked(self):
        def play(view, kinds, events):
            view.uri, view.loading = helper["PROFILE"], True
            view.emit("load-changed", events.STARTED)
            self.assertTrue(view.emit("decide-policy", decision("resp", "https://portal.example/x"),
                                      kinds.RESPONSE))

        result, view = run_helper("refresh", play)
        self.assertEqual(result, "blocked:portal.example")

    def test_the_sign_in_window_keeps_going_past_a_blocked_page(self):
        def play(view, kinds, events):
            view.uri, view.loading = "https://auth.42.fr/login", True
            view.emit("load-changed", events.STARTED)
            view.emit("load-changed", events.FINISHED)
            view.loading = False
            # A captcha frame loads; a link out of the sign-in is clicked.
            self.assertFalse(view.emit("decide-policy", decision("nav", "https://hcaptcha.com/x"),
                                       kinds.NAVIGATION_ACTION))
            view.uri, view.loading = "https://elsewhere.example/", True
            view.emit("load-changed", events.STARTED)
            self.assertEqual(view.stopped, 1)
            # A download is never saved.
            download = decision("resp", "https://auth.42.fr/file.zip")
            download.is_mime_type_supported.return_value = False
            self.assertTrue(view.emit("decide-policy", download, kinds.RESPONSE))
            download.ignore.assert_called_once()

        result, _ = run_helper("sign-in", play)
        # Still open (then closed by the person): not ended by the block.
        self.assertEqual(result, "cancel")

    def test_link_downloads_are_cancelled_where_they_start(self):
        # A link with the download attribute, in the page or any frame, never
        # reaches the response decision: WebKit only reports the download.
        for mode in ("sign-in", "refresh"):
            started = []

            def play(view, kinds, events):
                handlers = [c.args[1] for c in view.context.connect.call_args_list
                            if c.args and c.args[0] == "download-started"]
                self.assertEqual(len(handlers), 1, mode)
                download = mock.MagicMock()
                handlers[0](view.context, download)
                started.append(download)

            run_helper(mode, play)
            self.assertEqual(len(started), 1, mode)
            started[0].cancel.assert_called_once_with()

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
