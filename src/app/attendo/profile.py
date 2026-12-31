"""Sauron's dedicated, opt-in Attendo sign-in window. Only attendance and meal summaries leave this process.

Usage: profile.py <folder> <sign-in|review|refresh>. One result line goes to a
private copy of stdout (see the end of this file). Sauron reads it in
src/app/attendo: Report::parse (report.rs) and parse_helper_output
(helper.rs). Change both sides together.

Success is the summary from summary():
  - a header line: start end total target previous today estimate counted
    d1..d7 [today_secs today_counted]. Hours are in seconds; -1 means unknown.
    The today pair is "- ?" while the portal has no row for today yet.
  - the as_of date line, then " meals " and today's meals when known.
  - history rows from history(): date secs counted sponsored can_count meals.
    A flag is 1, 0 or ? (unknown).

Failure is exactly one token: missing:gi|gtk|webkit, display, cancel, login,
offline, tls, timeout, renderer[:crashed|memory], blocked:<host> or
format[:empty|counted|size|decode|parse].
"""
import datetime as dt
import html
import json
import math
import os
import re
import sys
from urllib.parse import urlsplit

ATTENDO_HOST = "attendo.1337.ma"
PROFILE = f"https://{ATTENDO_HOST}/students/profile"
# The largest profile page read.
MAX_PAGE = 4 * 1024 * 1024
MEALS = ("breakfast", "lunch", "dinner", "snack")
# The meals of every day: none was had only when each of them says so.
DAILY_MEALS = ("breakfast", "lunch", "dinner")
# Record flags that say a meal was had.
CONSUMED = ("consumed", "eaten", "taken", "scanned")
# Days of meal details sent back.
HISTORY_DAYS = 14
# Sauron kills this helper 10 s (interactive) or 5 s later than these
# (INTERACTIVE_TIMEOUT and REFRESH_TIMEOUT in helper.rs).
INTERACTIVE_SECONDS, REFRESH_SECONDS = 600, 30
# When a sign-in still shows no profile, offer to go back to it.
RETRY_OFFER_SECONDS = 12
# The WebKitPolicyError code of a load page_rules refused (WebKit names it
# only in its own sources: kWKErrorCodeFrameLoadBlockedByContentBlocker).
CONTENT_BLOCKED = 104


def date(value):
    return dt.date.fromisoformat(str(value)[:10])


# A period is 7 counted days, over any number of calendar days.
PERIOD_HOURS = 62 * 24


def seconds(hours, maximum=168):
    if type(hours) not in (int, float) or not 0 <= hours <= maximum or not math.isfinite(hours):
        raise ValueError("invalid time")
    return round(hours * 3600)


def flag(row, *keys):
    for key in keys:
        if type(row.get(key)) is bool:
            return row[key]
    return None


def meal_labels(row):
    """Only consumption records describe what was eaten. A menu isn't a receipt."""
    result = []
    for key in MEALS:
        if flag(row, key, "had" + key.title()) is True:
            result.append(key.title())
    meals = row.get("mealsTaken", row.get("meals", []))
    if isinstance(meals, dict):
        meals = [k.title() for k in MEALS if meals.get(k) is True]
    if isinstance(meals, list):
        for item in meals:
            if isinstance(item, dict):
                if flag(item, *CONSUMED) is False or item.get("status") in ("cancelled", "planned", "reserved"):
                    continue
                item = item.get("dish") or item.get("mealType") or item.get("name") or item.get("type")
            if isinstance(item, str):
                text = " ".join(item.split())
                if text and all(c.isprintable() for c in text):
                    result.append(text[:36])
    return result


def bare(uri):
    """The address without its query, fragment and trailing slash."""
    return (uri or "").split("?")[0].split("#")[0].rstrip("/")


def mark(value):
    return "?" if value is None else str(int(value))


def meals_text(row):
    labels = list(dict.fromkeys(meal_labels(row) + row.get("labels", [])))
    ate = flag(row, "hasEaten", "ate", "hadMeal", "hasMeal")
    text = " · ".join(labels) or {True: "Meal recorded", False: "No meal", None: "—"}[ate]
    # Bound the complete response below the helper's stdout pipe capacity.
    return text.encode("utf-8")[:100].decode("utf-8", "ignore")


def history(stream, rows, today):
    # Daily attendance, sponsorship and food are independent. Never infer any
    # one from another, especially when the portal has not published a day yet.
    # The portal sends "meals": [{date, breakfast, lunch, dinner}], each a flag.
    now = {}
    for match in re.finditer(r'"(meals|mealHistory|mealLogs|mealsTaken)"\s*:\s*(?=\[)', stream):
        try:
            records = json.JSONDecoder().raw_decode(stream, match.end())[0]
        except ValueError:
            continue
        for record in records:
            if not isinstance(record, dict) or flag(record, *CONSUMED) is False:
                continue
            try:
                day = date(record.get("date") or record.get("consumedAt"))
            except ValueError:
                continue
            if not today - dt.timedelta(days=HISTORY_DAYS) <= day <= today:
                continue
            labels = meal_labels(record) or meal_labels({"meals": [record]})
            # A day off without a meal has nothing to say.
            if not labels and day != today and day not in rows:
                continue
            row = now if day == today else rows.setdefault(day, {})
            row.setdefault("labels", []).extend(labels)
            if all(record.get(key) is False for key in DAILY_MEALS):
                row.setdefault("hadMeal", False)
    eaten = meals_text(now)
    output = [str(today) if eaten == "—" else f"{today} meals {eaten}"]
    recent = today - dt.timedelta(days=HISTORY_DAYS)
    oldest = min(recent, today.replace(day=1))
    for day, row in sorted(rows.items(), reverse=True):
        if not oldest <= day < today:
            continue
        # The month chart needs only dated hours and the counted flag.
        if day < recent:
            row = {key: row[key] for key in ("secs", "counted") if key in row}
        fields = [str(day), str(row.get("secs", -1)), mark(flag(row, "counted")),
                  mark(flag(row, "sponsored", "isSponsored")),
                  mark(flag(row, "canCount", "canCountDay", "canMakeCount"))]
        output.append(" ".join(fields) + " " + meals_text(row))
    return output


def scripts(page, limit=4000):
    """The text of the page's script elements, found by plain search: a
    regular expression backtracks for seconds on a page with unclosed tags."""
    lower = page.lower()
    at = 0
    for _ in range(limit):
        open_at = lower.find("<script", at)
        if open_at < 0:
            return
        body = lower.find(">", open_at)
        close = lower.find("</script>", body + 1) if body >= 0 else -1
        if close < 0:
            return
        yield page[body + 1:close]
        at = close + 9


def summary(page, today, same_day=True):
    # Next.js may split the flight stream in the middle of a period.
    chunks = []
    for script in scripts(page):
        match = re.fullmatch(r"\s*self\.__next_f\.push\((.*)\)\s*;?\s*", script, re.S)
        if match:
            try:
                packet = json.loads(match[1])
            except ValueError:
                continue
            if isinstance(packet, list) and len(packet) > 1 and isinstance(packet[1], str):
                chunks.append(packet[1])
    stream = "".join(chunks) or page.replace(r'\"', '"')
    periods = {}
    for match in re.finditer(r'\{\s*"weekStart"\s*:', stream):
        try:
            item = json.JSONDecoder().raw_decode(stream, match.start())[0]
            start, end = date(item["weekStart"]), date(item["weekEnd"])
            if not start <= end or start > today or not isinstance(item["daily"], list):
                continue
            total = seconds(item["total"], PERIOD_HOURS)
            days = {}
            for row in item["daily"]:
                if not isinstance(row, dict):
                    continue
                try:
                    when = date(row.get("date"))
                    hours = row.get("hours", row.get("hoursLogged"))
                    value = seconds(hours, 24) if hours is not None else -1
                except ValueError:
                    continue
                if start <= when <= min(end, today):
                    days[when] = dict(row, secs=value, labels=[])
            key = (start, end)
            if key not in periods or len(days) >= len(periods[key][1]):
                periods[key] = (total, days)
        except (KeyError, TypeError, ValueError):
            continue
    if not periods:
        raise ValueError("empty")
    keys = sorted(periods)
    start, end = keys[-1]
    total, days = periods[keys[-1]]
    previous = periods[keys[-2]][0] if len(keys) > 1 else -1
    rows = {}
    for key in keys:
        rows.update(periods[key][1])
    counted = [row["secs"] for _, row in sorted(days.items()) if flag(row, "counted") is True]
    if len(counted) > 7:
        raise ValueError("counted")
    if len(counted) >= 7 and today > end and today not in days:
        # Its seven days are counted: the next period starts the day after
        # it ended (absent days have no row, so nothing else is known yet).
        previous, total, counted, days = total, 0, [], {}
        start = end + dt.timedelta(days=1)
        end = max(start, today - dt.timedelta(days=1))
    visible = html.unescape(re.sub(r"<[^>]*>", " ", page))
    target = re.search(r"Attendance\s+target\s+(\d+(?:\.\d+)?)\s*h\s+per\s+counted-day\s+period", visible, re.I)
    # The goal and today's reading are optional: an odd value falls back to
    # "unknown" instead of throwing the whole profile away.
    try:
        goal = seconds(float(target[1])) if target else 0
    except ValueError:
        goal = 0
    recorded = re.findall(r'"todayHours"\s*:\s*(\d+(?:\.\d+)?|null)', stream)
    estimates = re.findall(r'"todayHoursEstimation"\s*:\s*(?:"(\d{1,2}:[0-5]\d)(?::[0-5]\d)?"|null)', stream)
    active = days.get(today, {}).get("secs", -1)
    estimated = False
    try:
        if recorded and recorded[-1] != "null":
            active = seconds(float(recorded[-1]), 24)
        elif active < 0 and estimates and estimates[-1]:
            h, m = map(int, estimates[-1].split(":"))
            active, estimated = seconds(h + m / 60, 24), True
    except ValueError:
        active, estimated = days.get(today, {}).get("secs", -1), False
    if not same_day:
        # Asked for before midnight: today's hours may be yesterday's.
        active, estimated = -1, False
    values = [start, end, total, goal, previous, active, int(estimated), len(counted)]
    row = days.get(today)
    today_row = ["-", "?"] if row is None else [str(row["secs"]), mark(flag(row, "counted"))]
    header = " ".join(map(str, values + (counted + [0] * 7)[:7] + today_row))
    return "\n".join([header, *history(stream, rows, today)])


def trusted(uri, interactive):
    try:
        url = urlsplit(uri or "")
        host, port = url.hostname or "", url.port
    except ValueError:
        return False
    if url.scheme != "https" or url.username or url.password or port not in (None, 443):
        return False
    if host == ATTENDO_HOST:
        return True
    # 42's sign-in: auth.42.fr, then the intranet (api., profile., signin.).
    return interactive and (host == "auth.42.fr" or host == "intra.42.fr" or host.endswith(".intra.42.fr"))


def navigation_allowed(uri, current, interactive, user_gesture):
    # 42 creates a blank document during sign-in. It is never a profile source.
    if uri == "about:blank":
        return (interactive and not user_gesture and trusted(current, True)
                and urlsplit(current).hostname == "auth.42.fr")
    return trusted(uri, interactive)


def page_rules(interactive):
    """WebKit content rules that hold the page itself (the top frame) to
    trusted()'s allow-list. WebKit applies them in the page's own process
    before a request leaves, to every load of the page: a link, a script, a
    form, a frame sending it to `_top`, a redirect. Unlike the navigation
    policy, it tells the page from its frames, so frames stay free."""
    hosts = [re.escape(ATTENDO_HOST)]
    if interactive:
        hosts += [r"auth\.42\.fr", r"intra\.42\.fr", r"[a-z0-9.-]+\.intra\.42\.fr"]
    page = {"resource-type": ["document"], "load-context": ["top-frame"]}
    # Block every page load, then let through the allowed hosts. WebKit has
    # already removed the default port and lowered the host; any user info
    # or other port doesn't match and stays blocked.
    rules = [{"trigger": {"url-filter": ".*", **page}, "action": {"type": "block"}}]
    rules += [{"trigger": {"url-filter": f"^https://{host}/", **page},
               "action": {"type": "ignore-previous-rules"}} for host in hosts]
    return json.dumps(rules)


def frame_may_load(uri, page_held):
    """What a navigation WebKit can't place may load. An empty frame sends
    no request. Any other secure page only while page_rules hold the page
    itself to the allow-list, so that only a frame (a captcha) gets there."""
    if uri in ("about:blank", "about:srcdoc"):
        return True
    try:
        url = urlsplit(uri or "")
        port = url.port
    except ValueError:
        return False
    return (page_held and url.scheme == "https" and bool(url.hostname) and not url.username
            and not url.password and port in (None, 443))


def navigation_decision(uri, current, interactive, user_gesture, page_held):
    """What to do with a navigation, which WebKit asks about for the page
    and for each frame in it alike, without saying which: "use" it,
    "ignore" it, or "tell": ignore it and say so, as someone clicked it.
    `page_held` says whether page_rules are installed. Without them, the
    page and its frames alike are held to the allow-list here, before
    anything is sent; a frame is never fatal."""
    if navigation_allowed(uri, current, interactive, user_gesture) or frame_may_load(uri, page_held):
        return "use"
    return "tell" if interactive and user_gesture else "ignore"


def hold_page(WebKit2, GLib, view, folder, interactive, then):
    """Install page_rules on `view`, then call `then` with whether they hold
    the page. A WebKit without content rules, or one refusing these, leaves
    the stricter navigation policy alone in charge."""
    store_type = getattr(WebKit2, "UserContentFilterStore", None)
    if store_type is None:
        return then(False)
    # WebKit compiles the rules into this folder, part of its own cache.
    store = store_type.new(os.path.join(folder, "cache", "rules"))

    def saved(_, task):
        try:
            rules = store.save_finish(task)
        except Exception:
            # GLib.Error: WebKit couldn't compile or store the rules.
            return then(False)
        view.get_user_content_manager().add_filter(rules)
        return then(True)

    name = "sign-in-page" if interactive else "refresh-page"
    store.save(name, GLib.Bytes.new(page_rules(interactive).encode()), None, saved)
    return None


def main_frame_allowed(uri, shown, interactive):
    """Whether the page itself (not a frame) may be at `uri`; `shown` is
    the last allowed page, for 42's blank document."""
    return navigation_allowed(uri, shown, interactive, False)


def blocked_result(uri, interactive):
    """The result when the page itself was sent to `uri`, which it may not
    load: None in the sign-in window (it says so and offers the way back)."""
    if interactive:
        return None
    if trusted(uri, True):
        return "login"
    return "blocked:" + blocked_origin(uri)


def landed_after_sign_in(uri):
    """An Attendo page that isn't the profile or a sign-in step."""
    try:
        url = urlsplit(uri or "")
    except ValueError:
        return False
    path = url.path.lower()
    return (url.scheme == "https" and url.hostname == ATTENDO_HOST
            and not path.rstrip("/").endswith("/students/profile")
            and not any(word in path for word in ("login", "signin", "sign-in", "auth", "callback", "oauth")))


def interrupted(error, webkit):
    return (error.matches(webkit.NetworkError.quark(), webkit.NetworkError.CANCELLED)
            or error.matches(webkit.PolicyError.quark(),
                             webkit.PolicyError.FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE))


def blocked_origin(uri):
    """Privacy-safe host or scheme token for diagnostics. Never emits path, query or credentials."""
    if not isinstance(uri, str) or any(ord(c) < 32 or ord(c) == 127 for c in uri):
        return "invalid"
    try:
        url = urlsplit(uri)
    except ValueError:
        return "invalid"
    scheme = re.sub(r"[^a-z0-9+.-]", "", (url.scheme or "").lower())[:16]
    host = (url.hostname or "").lower()
    if host and re.fullmatch(r"[a-z0-9.-]{1,64}", host):
        if scheme and scheme != "https":
            return f"{scheme}:{host}"[:64]
        try:
            port = url.port
        except ValueError:
            return f"{host}:port"[:64]
        if port not in (None, 443):
            return f"{host}:{port}"[:64]
        return host
    return scheme or "unknown"


def login(folder, mode):
    interactive = mode in ("sign-in", "review")
    reviewing = mode == "review"
    try:
        import gi
    except ImportError:
        return "missing:gi"
    try:
        gi.require_version("Gtk", "3.0")
        from gi.repository import Gtk, GLib
    except (ImportError, ValueError):
        return "missing:gtk"
    try:
        try:
            gi.require_version("WebKit2", "4.1")
        except ValueError:
            gi.require_version("WebKit2", "4.0")
        from gi.repository import WebKit2
    except (ImportError, ValueError):
        return "missing:webkit"
    ok, _ = Gtk.init_check([])
    if not ok:
        return "display"

    os.umask(0o077)
    data = WebKit2.WebsiteDataManager(base_data_directory=folder, base_cache_directory=os.path.join(folder, "cache"))
    context = WebKit2.WebContext.new_with_website_data_manager(data)
    context.set_sandbox_enabled(True)
    # WebKit owns this one site's session. Sauron never reads a cookie or a password.
    context.get_cookie_manager().set_persistent_storage(os.path.join(folder, "session.db"), WebKit2.CookiePersistentStorage.SQLITE)
    # Nothing is ever downloaded. A link with the download attribute (or a
    # script clicking one, in the page or in any frame) starts its download
    # straight away, without a response decision to ignore: cancel it here.
    context.connect("download-started", lambda _, download: download.cancel())
    view = WebKit2.WebView.new_with_context(context)
    window = Gtk.Window(title="Sauron · 1337 Attendo" if reviewing else "Sauron · Sign in to 1337 Attendo")
    window.set_position(Gtk.WindowPosition.CENTER)
    window.set_default_size(860, 720)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
    origin = Gtk.Label(label=PROFILE)
    box.pack_start(origin, False, False, 4)

    def prompt():
        return "Make your changes below." if reviewing else "Follow the sign-in prompts below."

    feedback = Gtk.Label(label=prompt())
    feedback.set_line_wrap(True)
    box.pack_start(feedback, False, False, 0)
    retry = Gtk.Button.new_with_label("Return to Attendo and check my session")
    retry.set_no_show_all(True)

    def offer_retry(message=None):
        if message:
            feedback.set_text(message)
        retry.show()
        return False

    retry.connect("clicked", lambda _: view.load_uri(PROFILE))
    box.pack_start(retry, False, False, 0)
    if reviewing:
        # Changes are made by the student on the official page. Afterward,
        # read a fresh profile instead of assuming the server accepted them.
        button = Gtk.Button.new_with_label("Refresh and close")

        def finish_review(_):
            nonlocal reviewing
            if view.is_loading():
                return
            reviewing = False
            button.set_sensitive(False)
            view.load_uri(PROFILE)

        button.connect("clicked", finish_review)
        box.pack_start(button, False, False, 0)
    box.pack_start(view, True, True, 0)
    window.add(box)
    result = []

    def done(value):
        if not result:
            result.append(value)
            Gtk.main_quit()
        return False

    def tell_blocked(uri):
        offer_retry(f"Blocked navigation to {blocked_origin(uri)}. You can return to Attendo below.")

    # The last allowed address of the page itself, whether it is being
    # stopped right now (stopping it reports the stop back to us), and
    # whether page_rules hold it (see hold_page).
    shown = [PROFILE]
    stopping = [False]
    page_held = [False]

    def main_frame_blocked(uri):
        """The page itself went where it may not: stop it there."""
        if stopping[0]:
            return
        stopping[0] = True
        try:
            if view.is_loading():
                view.stop_loading()
        finally:
            stopping[0] = False
        outcome = blocked_result(uri, interactive)
        if outcome is None:
            tell_blocked(uri)
        else:
            done(outcome)

    def main_frame_checks(uri):
        """True when the page itself may be at `uri` (signals that are
        only about the page: its loads, its failures, its main response)."""
        if not uri:
            return True
        if not main_frame_allowed(uri, shown[0], interactive):
            main_frame_blocked(uri)
            return False
        if uri != "about:blank":
            shown[0] = uri
        return True

    def policy(_, decision, kind):
        if kind == WebKit2.PolicyDecisionType.NEW_WINDOW_ACTION:
            decision.ignore()
            return True
        if kind == WebKit2.PolicyDecisionType.RESPONSE:
            if decision.is_main_frame_main_resource():
                response = decision.get_response()
                # Where the page ended up, after any redirects.
                if not main_frame_checks(response.get_uri()):
                    decision.ignore()
                    return True
                if response.get_content_length() > MAX_PAGE:
                    decision.ignore()
                    done("format:size")
                    return True
            # A response the view can't show would become a download: refuse
            # it here (link downloads are cancelled where they start).
            if not decision.is_mime_type_supported():
                decision.ignore()
                return True
        if kind == WebKit2.PolicyDecisionType.NAVIGATION_ACTION:
            action = decision.get_navigation_action()
            target = action.get_request().get_uri()
            verdict = navigation_decision(target, view.get_uri(), interactive,
                                          action.is_user_gesture(), page_held[0])
            if verdict != "use":
                decision.ignore()
                if verdict == "tell":
                    tell_blocked(target)
                return True
        return False

    def read(resource, task):
        try:
            raw = resource.get_data_finish(task)
            if len(raw) > MAX_PAGE:
                return done("format:size")
            try:
                html_text = bytes(raw).decode("utf-8")
            except UnicodeDecodeError:
                return done("format:decode")
            # The computer's own date, as Sauron uses for Log time.
            today = dt.date.today()
            return done(summary(html_text, today, today == asked[0]))
        except ValueError as err:
            code = err.args[0] if err.args and err.args[0] in ("empty", "counted") else "parse"
            return done(f"format:{code}")
        except Exception:
            return done("format:parse")

    load_failed = False
    visits = [0]
    # The date when the page was asked for.
    asked = [dt.date.today()]

    def loaded(_, event):
        nonlocal load_failed
        if event == WebKit2.LoadEvent.STARTED:
            asked[0] = dt.date.today()
            load_failed = False
            feedback.set_text(prompt())
        uri = view.get_uri() or ""
        # These events are the page's own, never a frame's.
        if not main_frame_checks(uri):
            return
        # WebKit emits FINISHED even after a failed or cancelled navigation.
        if load_failed:
            return
        if not trusted(uri, interactive):
            return
        origin.set_text("https://" + urlsplit(uri).hostname)
        if event == WebKit2.LoadEvent.FINISHED and not reviewing:
            resource = view.get_main_resource()
            path = bare(uri)
            # The document itself must be the profile, not another page whose
            # address was changed to it by script.
            source = bare(resource.get_uri() if resource else None)
            if path == PROFILE and source == PROFILE and trusted(resource.get_uri(), False):
                resource.get_data(None, read)
            elif (path == PROFILE or landed_after_sign_in(uri)) and visits[0] < 3:
                # Signed in, but the portal opened another page (its home or
                # dashboard) or changed the route client-side: go to the profile,
                # where the hours are.
                visits[0] += 1
                view.load_uri(PROFILE)
            elif not interactive:
                done("login")

    def check_route(*_):
        # A client-side transition may change the URL without requesting a new
        # document. Load the profile itself once so we parse a real response.
        uri = bare(view.get_uri())
        resource = view.get_main_resource()
        if not load_failed and not reviewing and uri == PROFILE and not view.is_loading() and resource:
            source = bare(resource.get_uri())
            if source != PROFILE:
                view.load_uri(PROFILE)
        return False

    def failed(_, event, uri, error):
        nonlocal load_failed
        # Only the page's own loads fail here: one sent where it may not go
        # (a redirect ignored above, say) ends as blocked, not offline.
        if not main_frame_checks(uri):
            load_failed = True
            return True
        if error.matches(WebKit2.PolicyError.quark(), CONTENT_BLOCKED):
            # page_rules refused where a redirect sent the page. This names
            # the address it left; address_changed has already checked, and
            # reported, the one it was sent to.
            load_failed = True
            if interactive:
                offer_retry()
            else:
                done("blocked:unknown")
            return True
        # WebKit can cancel an earlier load when following a redirect: that
        # isn't a failure, and mustn't stop the next page from being read.
        if interrupted(error, WebKit2):
            return True
        load_failed = True
        if interactive:
            offer_retry("Page could not load. Return to Attendo to try again.")
        else:
            done("offline")
        return True

    def terminated(_, reason=None):
        if reason == getattr(WebKit2.WebProcessTerminationReason, "CRASHED", None):
            return done("renderer:crashed")
        if reason == getattr(WebKit2.WebProcessTerminationReason, "EXCEEDED_MEMORY_LIMIT", None):
            return done("renderer:memory")
        return done("renderer")

    def address_changed(*_):
        # A redirect changes the page's address before page_rules refuse
        # the new one, and that refusal names only the address it left.
        main_frame_checks(view.get_uri())
        GLib.timeout_add(500, check_route)

    view.connect("notify::uri", address_changed)
    view.connect("decide-policy", policy)
    view.connect("load-changed", loaded)
    view.connect("load-failed", failed)
    view.connect("load-failed-with-tls-errors", lambda *_: done("tls"))
    view.connect("web-process-terminated", terminated)
    if mode == "sign-in":
        GLib.timeout_add_seconds(RETRY_OFFER_SECONDS, offer_retry)
    window.connect("delete-event", lambda *_: done("cancel"))
    if interactive:
        window.show_all()
    parent = os.getppid()
    GLib.timeout_add_seconds(1, lambda: os.getppid() == parent or done("cancel"))
    GLib.timeout_add_seconds(INTERACTIVE_SECONDS if interactive else REFRESH_SECONDS, lambda: done("timeout"))

    def start(held):
        page_held[0] = held
        view.load_uri(PROFILE)

    hold_page(WebKit2, GLib, view, folder, interactive, start)
    if not result:
        Gtk.main()
    return result[0] if result else "cancel"


if __name__ == "__main__":
    # The result goes to a private copy of stdout; stdout itself, which
    # GLib's debug messages and WebKit's helper processes inherit, becomes
    # stderr (discarded by Sauron).
    out = os.fdopen(os.dup(1), "w")
    os.dup2(2, 1)
    sys.stdout = sys.stderr
    out.write(login(sys.argv[1], sys.argv[2]) + "\n")
    out.flush()
