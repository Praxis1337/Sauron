//! A notification call read off the bus: a freedesktop Notify call or a
//! GTK app's AddNotification, turned into a `Notice`, with its light
//! markup dropped.
use super::{
    cut, next_key, tone, Action, Gtk, Notice, BODY_MOST, BUS_NAME_MOST, ID_MOST, NAME_MOST,
    TITLE_MOST,
};
use std::{collections::HashMap, sync::Arc, time::SystemTime};
use zbus::zvariant::{OwnedValue, Value};

/// How many of a notification's buttons are kept, and how long a label may
/// be.
const BUTTONS_MOST: usize = 3;
const LABEL_MOST: usize = 40;

/// A Notify call's arguments: app, replaces id, icon, summary, body,
/// actions, hints, timeout.
pub(super) type Args = (
    String,
    u32,
    String,
    String,
    String,
    Vec<String>,
    HashMap<String, OwnedValue>,
    i32,
);

fn text(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::Value(v) => text(v),
        _ => None,
    }
}

/// A hint that's on: apps send it as a boolean or a number.
fn flag(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::U8(n) => *n != 0,
        Value::I32(n) => *n != 0,
        Value::U32(n) => *n != 0,
        Value::Value(v) => flag(v),
        _ => false,
    }
}

/// The name a notification goes by when nothing names its app.
const UNNAMED_APP: &str = "Notification";

/// Markup may make the raw text up to this many times longer than its words.
const MARKUP_ROOM: usize = 8;

/// The words of a notification's raw text, at most `most` characters. Cut
/// before reading: the markup is dropped from a bounded piece, then the
/// words are cut to their length.
fn words(raw: &str, most: usize) -> String {
    cut(&plain(cut(raw, most * MARKUP_ROOM)), most).to_owned()
}

/// An app's name from its id's last part: "org.gnome.Nautilus" reads
/// "Nautilus". None when that part is empty.
fn name_from_id(id: &str) -> Option<String> {
    let last = id.rsplit('.').next()?;
    Some(cut(last, NAME_MOST).to_owned()).filter(|l| !l.is_empty())
}

/// A Notify call as a notification, and the server's id of the one it
/// replaces (0 for none).
pub(super) fn notice(args: Args, at: SystemTime) -> Option<(Notice, u32)> {
    let (app, replaces, icon, summary, body, _actions, hints, _timeout) = args;
    // Without a name, the app's desktop entry: "org.gnome.Nautilus" reads
    // "Nautilus".
    let entry = hints
        .get("desktop-entry")
        .and_then(|v| text(v))
        .map(|e| {
            cut(&e, ID_MOST)
                .trim()
                .trim_end_matches(".desktop")
                .to_owned()
        })
        .filter(|e| !e.is_empty());
    let app = Some(cut(&app, NAME_MOST).trim().to_owned())
        .filter(|a| !a.is_empty())
        .or_else(|| name_from_id(entry.as_deref()?))
        .unwrap_or_else(|| UNNAMED_APP.into());
    let title = words(&summary, TITLE_MOST);
    let body = words(&body, BODY_MOST);
    if title.is_empty() && body.is_empty() {
        return None;
    }
    let n = Notice {
        tone: tone(&app),
        app,
        title,
        body,
        at,
        key: next_key(),
        replaces: None,
        transient: hints.get("transient").is_some_and(|v| flag(v)),
        banner: true,
        entry,
        pids: Vec::new(),
        gtk: None,
        picture: notice_picture(&hints, &icon),
    };
    Some((n, replaces))
}

/// A GTK app's AddNotification as a notification. `name_of` finds the
/// app's name from its id (its desktop entry's), else the id's last part
/// stands in.
pub(super) fn gtk_notice(
    app_id: &str,
    fields: &HashMap<String, OwnedValue>,
    at: SystemTime,
    name_of: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<Notice> {
    let app_id = app_id.trim().trim_end_matches(".desktop");
    if app_id.is_empty() || app_id.len() > ID_MOST {
        return None;
    }
    let field = |k: &str| fields.get(k).and_then(|v| text(v)).unwrap_or_default();
    let title = words(&field("title"), TITLE_MOST);
    let body = words(&field("body"), BODY_MOST);
    if title.is_empty() && body.is_empty() {
        return None;
    }
    let app = name_of(app_id)
        .map(|n| cut(n.trim(), NAME_MOST).to_owned())
        .filter(|n| !n.is_empty())
        .or_else(|| name_from_id(app_id))
        .unwrap_or_else(|| UNNAMED_APP.into());
    let default = action(
        fields.get("default-action").and_then(|v| text(v)),
        fields.get("default-action-target"),
    );
    let buttons = fields
        .get("buttons")
        .map(|v| gtk_buttons(v))
        .unwrap_or_default();
    Some(Notice {
        tone: tone(&app),
        app,
        title,
        body,
        at,
        key: next_key(),
        replaces: None,
        transient: false,
        banner: true,
        entry: Some(app_id.to_owned()),
        pids: Vec::new(),
        gtk: Some(Gtk {
            app_id: app_id.to_owned(),
            default,
            buttons,
        }),
        picture: fields
            .get("icon")
            .and_then(|v| super::super::picture::from_gicon(v)),
    })
}

/// A Notify call's picture, as GNOME finds it: the pixels it sends, else
/// the image file it names, else its icon when that's a file (an icon's
/// name gives none: the app's tile stands in).
fn notice_picture(
    hints: &HashMap<String, OwnedValue>,
    icon: &str,
) -> Option<Arc<super::super::picture::Picture>> {
    use super::super::picture;
    let hint = |names: &[&str]| names.iter().find_map(|n| hints.get(*n));
    if let Some(p) =
        hint(&["image-data", "image_data", "icon_data"]).and_then(|v| picture::from_image_data(v))
    {
        return Some(p);
    }
    if let Some(p) = hint(&["image-path", "image_path"])
        .and_then(|v| text(v))
        .and_then(|path| picture::from_file(&path))
    {
        return Some(p);
    }
    picture::from_file(icon.trim())
}

/// An action as GTK names it ("app.open-chat"), and its target. Only the
/// app's own ("app.") can be run, as in GNOME; anything else brings the
/// app up.
fn action(name: Option<String>, target: Option<&OwnedValue>) -> Action {
    let name = name
        .as_deref()
        .and_then(|n| n.strip_prefix("app."))
        .filter(|n| !n.is_empty() && n.len() <= BUS_NAME_MOST)
        .map(str::to_owned);
    let target = target
        .filter(|_| name.is_some())
        .and_then(|t| t.try_clone().ok())
        .map(Arc::new);
    Action { name, target }
}

/// A GTK notification's buttons: each a label, an action and its target.
fn gtk_buttons(v: &Value) -> Vec<(String, Action)> {
    let list = match v {
        Value::Array(a) => a,
        Value::Value(v) => return gtk_buttons(v),
        _ => return Vec::new(),
    };
    list.iter()
        .filter_map(|b| {
            let fields = HashMap::<String, OwnedValue>::try_from(b.try_clone().ok()?).ok()?;
            let label = fields.get("label").and_then(|v| text(v))?;
            let label = cut(label.trim(), LABEL_MOST).to_owned();
            let act = action(
                fields.get("action").and_then(|v| text(v)),
                fields.get("target"),
            );
            (!label.is_empty() && act.name.is_some()).then_some((label, act))
        })
        .take(BUTTONS_MOST)
        .collect()
}

/// The markup notifications may use. Anything else that looks like a tag
/// ("2 < 3", "<3") is text.
const TAGS: [&str; 8] = ["a", "b", "br", "i", "img", "p", "span", "u"];
/// How far into a tag its closing '>' is looked for.
const TAG_MOST: usize = 512;

/// The markup tag `s` starts with: its length, and whether it breaks the
/// line. Only a whole, known tag, opening or closing, with or without
/// attributes.
fn tag_at(s: &str) -> Option<(usize, bool)> {
    let rest = s.strip_prefix('<')?;
    let (closing, rest) = match rest.strip_prefix('/') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let name_len = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let name = rest[..name_len].to_ascii_lowercase();
    if !TAGS.contains(&name.as_str()) {
        return None;
    }
    let after = &rest[name_len..];
    if !after.starts_with(['>', '/', ' ', '\t', '\n']) {
        return None;
    }
    let mut quote = None;
    for (i, c) in after.char_indices().take(TAG_MOST) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => {
                let len = 1 + usize::from(closing) + name_len + i + 1;
                return Some((len, name == "br" || name == "p"));
            }
            // Another starts first: this one wasn't a tag.
            (None, '<') => return None,
            _ => {}
        }
    }
    None
}

/// Notification text is light markup: keep the words, drop the tags,
/// decode the entities, and put it on one line.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(off) = s[i..].find('<') {
        let at = i + off;
        out.push_str(&s[i..at]);
        match tag_at(&s[at..]) {
            Some((len, breaks)) => {
                if breaks {
                    out.push(' ');
                }
                i = at + len;
            }
            None => {
                out.push('<');
                i = at + 1;
            }
        }
    }
    out.push_str(&s[i..]);
    let out = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::super::{activate, fingerprint};
    use super::*;

    fn args(app: &str, replaces: u32, summary: &str, body: &str) -> Args {
        (
            app.into(),
            replaces,
            String::new(),
            summary.into(),
            body.into(),
            Vec::new(),
            HashMap::new(),
            -1,
        )
    }

    #[test]
    fn a_notify_call_reads_as_plain_text() {
        let n = notice(
            args(
                "Chat",
                0,
                "Yassine &amp; Mouad",
                "<b>pushed</b> the fix<br/>check &lt;it&gt;",
            ),
            SystemTime::now(),
        )
        .unwrap()
        .0;
        assert_eq!(n.app, "Chat");
        assert_eq!(n.title, "Yassine & Mouad");
        assert_eq!(n.body, "pushed the fix check <it>");
        assert_eq!(n.letter(), "C");
        assert!(notice(args("Chat", 0, " ", ""), SystemTime::now()).is_none());
        // No app name: its desktop entry's last part.
        let mut a = args("", 0, "Done", "");
        a.6.insert(
            "desktop-entry".into(),
            OwnedValue::try_from(Value::from("org.gnome.Nautilus")).unwrap(),
        );
        let (n, replaces) = notice(a, SystemTime::now()).unwrap();
        assert_eq!(n.app, "Nautilus");
        assert_eq!(n.entry.as_deref(), Some("org.gnome.Nautilus"));
        assert_eq!((replaces, n.transient), (0, false));
        assert_eq!(tone("Chat"), tone("chat"), "an app keeps its colour");
        let a = Notice::example("Mail", "Hi", "there");
        let print = fingerprint(&a);
        assert_eq!(print, fingerprint(&Notice::example("Mail", "Hi", "there")));
        assert_ne!(print, fingerprint(&Notice::example("Mail", "Hi", "again")));
        // A transient one, and the id of the one it updates.
        let mut a = args("Chat", 7, "Typing", "");
        a.6.insert(
            "transient".into(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        let (n, replaces) = notice(a, SystemTime::now()).unwrap();
        assert_eq!((replaces, n.transient), (7, true));
    }

    #[test]
    fn markup_is_only_real_tags() {
        assert_eq!(plain("2 < 3 and 5 > 4"), "2 < 3 and 5 > 4");
        assert_eq!(plain("I <3 you"), "I <3 you");
        assert_eq!(plain("a<b"), "a<b");
        assert_eq!(plain("<bold>x</bold>"), "<bold>x</bold>");
        assert_eq!(plain("<b>bold</b> <I>it</I> <u>u</u>"), "bold it u");
        assert_eq!(
            plain(r#"<a href="https://x.org/?a=1&amp;b>2">link</a> done"#),
            "link done"
        );
        assert_eq!(
            plain("one<br>two<br/>three<p>four</p>"),
            "one two three four"
        );
        assert_eq!(plain(r#"<img src="a.png" alt="pic"/>see"#), "see");
        assert_eq!(plain(r#"<span weight="bold">hi</span>"#), "hi");
        // An unfinished tag is text, and so is everything after it.
        assert_eq!(plain("x <b y"), "x <b y");
        assert_eq!(plain("<b <i>z</i>"), "<b z");
        assert_eq!(plain("&lt;b&gt; stays"), "<b> stays");
    }

    #[test]
    fn long_text_is_cut_before_it_is_read() {
        assert_eq!(cut("héllo", 2), "hé");
        assert_eq!(cut("hé", 5), "hé");
        assert_eq!(cut("", 3), "");
        let long = "é".repeat(5000);
        let (n, _) = notice(args("Chat", 0, &long, &long), SystemTime::now()).unwrap();
        assert_eq!(n.title.chars().count(), TITLE_MOST);
        assert_eq!(n.body.chars().count(), BODY_MOST);
        let n = notice(args(&"a".repeat(500), 0, "x", ""), SystemTime::now())
            .unwrap()
            .0;
        assert_eq!(n.app.len(), NAME_MOST);
        // Markup past the cut can't swallow the rest.
        let tagged = format!("<b>{}</b>", "w ".repeat(3000));
        let n = notice(args("Chat", 0, "t", &tagged), SystemTime::now())
            .unwrap()
            .0;
        assert!(n.body.starts_with("w w") && n.body.chars().count() <= BODY_MOST);
    }

    #[test]
    fn a_gtk_app_s_notification_says_what_a_click_runs() {
        let v = |x: Value| OwnedValue::try_from(x).unwrap();
        let mut fields = HashMap::new();
        fields.insert("title".to_owned(), v(Value::from("Updates ready")));
        fields.insert("body".to_owned(), v(Value::from("3 to <b>install</b>")));
        fields.insert(
            "default-action".to_owned(),
            v(Value::from("app.show-updates")),
        );
        fields.insert("default-action-target".to_owned(), v(Value::from(7u32)));
        let button = |label: &str, action: &str| {
            let mut b: HashMap<String, Value> = HashMap::new();
            b.insert("label".into(), Value::from(label.to_owned()));
            b.insert("action".into(), Value::from(action.to_owned()));
            Value::from(b)
        };
        let mut list = zbus::zvariant::Array::new(
            zbus::zvariant::Signature::from_static_str_unchecked("a{sv}"),
        );
        for (l, a) in [
            ("Install", "app.install"),
            ("Elsewhere", "win.nope"),
            ("", "app.x"),
        ] {
            list.append(button(l, a)).unwrap();
        }
        fields.insert("buttons".to_owned(), v(Value::Array(list)));
        let mut asked = Vec::new();
        let n = gtk_notice(
            "org.gnome.Software.desktop",
            &fields,
            SystemTime::now(),
            &mut |a| {
                asked.push(a.to_owned());
                Some("Software".into())
            },
        )
        .unwrap();
        assert_eq!(asked, ["org.gnome.Software"]);
        assert_eq!(
            (n.app.as_str(), n.title.as_str()),
            ("Software", "Updates ready")
        );
        assert_eq!(n.body, "3 to install");
        assert_eq!(n.entry.as_deref(), Some("org.gnome.Software"));
        let g = n.gtk.as_ref().unwrap();
        assert_eq!(g.default.name.as_deref(), Some("show-updates"));
        assert!(g.default.target.is_some());
        let labels: Vec<_> = n.buttons().collect();
        assert_eq!(
            labels,
            ["Install"],
            "only the app's own actions, with a label"
        );
        assert!(activate(&n, None, 0) && activate(&n, Some(0), 0));
        assert!(!activate(&n, Some(5), 0));
        // No name in its entry: the id's last part. No action: the app.
        fields.remove("default-action");
        let n = gtk_notice("com.example.Chat", &fields, SystemTime::now(), &mut |_| {
            None
        })
        .unwrap();
        assert_eq!(n.app, "Chat");
        assert_eq!(
            n.gtk.as_ref().unwrap().default,
            Action {
                name: None,
                target: None
            }
        );
        assert!(gtk_notice("", &fields, SystemTime::now(), &mut |_| None).is_none());
        let empty = HashMap::new();
        assert!(gtk_notice("a.b", &empty, SystemTime::now(), &mut |_| None).is_none());
        // Another app's notification has nothing for the island to run.
        assert!(!activate(&Notice::example("Chat", "hi", ""), None, 0));
    }
}
