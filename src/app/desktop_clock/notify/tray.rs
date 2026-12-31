//! What the island keeps: the list of notifications, the banner on show
//! and those waiting their turn.
use super::{Notice, KEEP};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

/// How many banners wait their turn at most (the oldest go first), and how
/// long one may wait before it's no longer worth showing.
const WAIT_MOST: usize = 5;
const STALE: Duration = Duration::from_secs(120);
/// How long a banner stays; the next one waiting, after it; and how long
/// one stays once the pointer leaves it.
const HOLD: Duration = Duration::from_millis(4200);
const NEXT_HOLD: Duration = Duration::from_millis(2600);
const AFTER_HOVER: Duration = Duration::from_millis(1500);
/// A notification updated again this soon after its last update gets no new
/// banner (a download's progress, the volume).
const UPDATES_APART: Duration = Duration::from_secs(10);

/// What the island keeps: the notifications (newest first), how many
/// haven't been seen, the banner on show and those waiting their turn.
///
/// The list shows as one group today, keyed "". Folding still goes by a
/// group's key, because the island's list motion (x11) and its drawing
/// (paint) are keyed by group name.
#[derive(Default)]
pub struct Tray {
    pub list: Vec<Arc<Notice>>,
    pub unseen: usize,
    /// Do not disturb: no banners, only the moon.
    pub dnd: bool,
    /// How many of the unseen ones came since it was switched on.
    pub waited: usize,
    /// The keys of the groups unfolded on the list, showing all of theirs
    /// (else only the newest few). The island's one group is keyed "".
    pub open: Vec<String>,
    /// The notifications opened to their whole text, by key.
    pub full: Vec<u64>,
    /// Banners waiting their turn, and since when.
    queue: VecDeque<(Arc<Notice>, Instant)>,
    /// The banner, when it runs out, and how long it was given.
    banner: Option<(Arc<Notice>, Instant, Duration)>,
    /// The banner's light, and whose was the last one and when.
    halo: Option<Halo>,
    lit: Option<(String, Instant)>,
    /// Moments whose notification has no banner as the pill says it.
    held: Vec<u64>,
    /// The notifications updated lately, by key, and when.
    updated: Vec<(u64, Instant)>,
    /// Changes whenever any of it does.
    pub version: u64,
}

/// The light behind a banner's icon as it comes: how strong, how long, and
/// since when it's on screen.
#[derive(Clone, Debug)]
struct Halo {
    tones: [[u8; 3]; 3],
    much: f32,
    lasts: Duration,
    at: Option<Instant>,
}

/// The first banner's light and a following one's; and how long after it an
/// app's next banner has none.
const LIGHT: Duration = Duration::from_millis(2000);
const NEXT_LIGHT: Duration = Duration::from_millis(1000);
const SAME_APP: Duration = Duration::from_secs(60);

/// A banner's light at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BannerLight {
    pub tones: [[u8; 3]; 3],
    /// 0 to 1.
    pub level: f32,
}

/// A group on the list (today one, keyed "", holding every notification):
/// its key and where its notifications are in `Tray::list`, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub app: String,
    pub items: Vec<usize>,
}

/// The least time an update's words have on a banner about to end.
const READ: Duration = Duration::from_millis(1800);

impl Tray {
    /// A new notification. `quiet`: the island can't show a banner now
    /// (a card is open, the island is off screen, or GNOME shows its own),
    /// so it only goes on the list. Do Not Disturb only holds the banners
    /// back: it's kept whole.
    pub fn add(&mut self, n: Notice, now: Instant, quiet: bool) {
        self.version += 1;
        let n = Arc::new(n);
        let (mut listed, mut silent) = (!n.transient, false);
        if let Some(old) = n.replaces {
            let again = self.updated_lately(old, n.key, now);
            if self.replace(old, &n, now) {
                return;
            }
            // Its banner is over: it comes back as a new one, on top.
            let was = self.unlist(old);
            let same = was
                .as_ref()
                .is_some_and(|o| (&o.title, &o.body) == (&n.title, &n.body));
            listed |= was.is_some();
            silent = again || same;
        }
        if listed {
            self.list.insert(0, n.clone());
            self.list.truncate(KEEP);
            self.unseen = (self.unseen + 1).min(self.list.len());
            if self.dnd {
                self.waited = (self.waited + 1).min(self.unseen);
            }
        }
        if self.dnd || quiet || silent || !n.banner {
            return;
        }
        if self.banner.is_some() {
            if self.queue.len() >= WAIT_MOST {
                self.queue.pop_front();
            }
            self.queue.push_back((n, now))
        } else {
            self.light_up(&n, now, false);
            self.banner = Some((n, now + HOLD, HOLD))
        }
    }

    /// A banner is due: the light it comes with. One after another has
    /// less, and an app's own again none, so many at once don't flicker.
    fn light_up(&mut self, n: &Notice, now: Instant, after: bool) {
        let again = self.lit.as_ref().is_some_and(|(app, at)| {
            *app == n.app && now.saturating_duration_since(*at) < SAME_APP
        });
        self.halo = (!again).then(|| Halo {
            tones: n.tones(),
            much: if after { 0.5 } else { 1. },
            lasts: if after { NEXT_LIGHT } else { LIGHT },
            at: None,
        });
        self.lit = Some((n.app.clone(), now));
    }

    /// The light of the banner on show. It starts when the banner is first
    /// seen (`shows`) and runs once: it doesn't start over when the banner
    /// comes back after a question.
    pub fn light(&mut self, now: Instant, shows: bool) -> Option<BannerLight> {
        let halo = self.halo.as_mut()?;
        if halo.at.is_none() && shows {
            halo.at = Some(now);
        }
        let t = now.saturating_duration_since(halo.at?).as_secs_f32();
        let lasts = halo.lasts.as_secs_f32();
        if t >= lasts {
            self.halo = None;
            return None;
        }
        let smooth = |t: f32| {
            let t = t.clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        let level = halo.much * smooth(t / (lasts * 0.2)) * smooth((lasts - t) / (lasts * 0.55));
        Some(BannerLight {
            tones: halo.tones,
            level,
        })
    }

    /// The pill says this moment: its notification came with no banner.
    pub fn hold(&mut self, moment: u64) {
        self.held.push(moment);
    }

    /// Sauron's own of this moment gets its banner after all: the pill
    /// never got to say it. Only one held back for that: GNOME has shown
    /// any other, or it was read on the list.
    pub fn raise(&mut self, moment: u64, now: Instant) {
        let Some(i) = self.held.iter().position(|m| *m == moment) else {
            return;
        };
        self.held.remove(i);
        let mut own = self.list.iter();
        let found = own.find(|n| n.moment == Some(moment) && n.banner);
        let Some(n) = found.filter(|_| !self.dnd).cloned() else {
            return;
        };
        self.version += 1;
        if self.banner.is_some() {
            self.queue.push_back((n, now));
        } else {
            self.light_up(&n, now, false);
            self.banner = Some((n, now + HOLD, HOLD));
        }
    }

    /// Whether the one with key `old` was updated just before `now`; its
    /// update, `new`, is remembered in its place.
    fn updated_lately(&mut self, old: u64, new: u64, now: Instant) -> bool {
        self.updated
            .retain(|(_, at)| now.saturating_duration_since(*at) < UPDATES_APART);
        let before = self.updated.len();
        self.updated.retain(|(k, _)| *k != old);
        let lately = self.updated.len() < before;
        self.updated.push((new, now));
        lately
    }

    /// An update takes the place of the one with key `old` while its banner
    /// shows or waits: false when it doesn't. One that shows no banner here
    /// (it turned critical, and GNOME shows it) takes the old one's away.
    fn replace(&mut self, old: u64, n: &Arc<Notice>, now: Instant) -> bool {
        let shows = self
            .banner
            .as_ref()
            .is_some_and(|(b, until, _)| b.key == old && now < *until);
        if !shows && self.queue.iter().all(|(q, _)| q.key != old) {
            return false;
        }
        if let Some(o) = self.list.iter_mut().find(|o| o.key == old) {
            *o = n.clone();
        }
        if !n.banner {
            self.queue.retain(|(q, _)| q.key != old);
            if shows {
                self.skip(now);
            }
            return true;
        }
        if let Some((b, until, span)) = self.banner.as_mut().filter(|_| shows) {
            // New words have time to be read, once for each banner.
            let new = (&b.title, &b.body) != (&n.title, &n.body);
            if new && *until < now + READ && *span != READ {
                *until = now + READ;
                *span = READ;
            }
            *b = n.clone();
        }
        for (q, _) in self.queue.iter_mut().filter(|(q, _)| q.key == old) {
            *q = n.clone();
        }
        true
    }

    /// Off the list, no longer counted if it was unseen: the one with this
    /// key, if it was there.
    fn unlist(&mut self, key: u64) -> Option<Arc<Notice>> {
        self.full.retain(|k| *k != key);
        let i = self.list.iter().position(|o| o.key == key)?;
        if i < self.unseen {
            self.unseen -= 1;
        }
        // The newest `waited` are those Do not disturb held.
        if i < self.waited {
            self.waited -= 1;
        }
        Some(self.list.remove(i))
    }

    /// The next banner waiting that isn't too old to show.
    fn next_banner(&mut self, now: Instant) -> Option<(Arc<Notice>, Instant, Duration)> {
        while let Some((n, since)) = self.queue.pop_front() {
            if now.saturating_duration_since(since) < STALE {
                self.light_up(&n, now, true);
                return Some((n, now + NEXT_HOLD, NEXT_HOLD));
            }
        }
        None
    }

    /// The banner to show now; the next one waiting takes its place when it
    /// runs out. Under the pointer (`held`) it stays.
    pub fn banner(&mut self, now: Instant, held: bool) -> Option<Arc<Notice>> {
        if let Some((_, until, span)) = &mut self.banner {
            if held && *until < now + AFTER_HOVER {
                *until = now + AFTER_HOVER;
                *span = AFTER_HOVER;
            }
            if now >= *until {
                self.banner = self.next_banner(now);
                self.version += 1;
            }
        }
        self.banner.as_ref().map(|(n, ..)| n.clone())
    }

    /// The island shows something else for now (an alert, an eye break, a
    /// Share offer): the banners keep their turn. The one due shows in
    /// full once it's done, and none waiting goes stale meanwhile, however
    /// long it takes.
    pub fn hold_back(&mut self, now: Instant) {
        if let Some((_, until, span)) = &mut self.banner {
            *until = (*until).max(now + *span);
        }
        for (_, since) in &mut self.queue {
            *since = now;
        }
    }

    /// The banner to show on this pass: none while the island is `quiet`
    /// (they only count), none while it asks something (they keep their
    /// turn for after), else the one due; under the pointer (`held`) it
    /// stays.
    pub fn banner_now(
        &mut self,
        now: Instant,
        quiet: bool,
        asking: bool,
        held: bool,
    ) -> Option<Arc<Notice>> {
        if quiet {
            None
        } else if asking {
            self.hold_back(now);
            None
        } else {
            self.banner(now, held)
        }
    }

    /// How many banners wait behind the one on show.
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// When the banner on show runs out.
    pub fn until(&self) -> Option<Instant> {
        self.banner.as_ref().map(|(_, u, _)| *u)
    }

    /// How much of its time the banner on show has left, from 1 to 0.
    #[cfg(test)]
    pub fn countdown(&self, now: Instant) -> Option<f32> {
        self.banner.as_ref().map(|(_, until, span)| {
            let left = until.saturating_duration_since(now).as_secs_f32();
            (left / span.as_secs_f32().max(0.001)).clamp(0., 1.)
        })
    }

    /// On to the next banner waiting, if any; else the banner folds.
    pub fn skip(&mut self, now: Instant) {
        if self.banner.is_some() {
            self.banner = self.next_banner(now);
            self.version += 1;
        }
    }

    /// This one's read: off the list, and on to the next banner.
    pub fn read(&mut self, n: &Arc<Notice>, now: Instant) {
        self.remove(n.key, now);
    }

    /// The one with this key goes, wherever it is: read, dismissed, or
    /// taken back by its app.
    pub fn remove(&mut self, key: u64, now: Instant) {
        self.unlist(key);
        self.queue.retain(|(q, _)| q.key != key);
        if self.banner.as_ref().is_some_and(|(b, ..)| b.key == key) {
            self.skip(now);
        }
        let apps: Vec<&str> = self.list.iter().map(|n| n.app.as_str()).collect();
        // The one group's key is "": it stays while anything's on the list.
        self.open
            .retain(|a| a.is_empty() && !apps.is_empty() || apps.contains(&a.as_str()));
        self.version += 1;
    }

    /// The one with this key, if it's still on the list.
    pub fn find(&self, key: u64) -> Option<&Arc<Notice>> {
        self.list.iter().find(|n| n.key == key)
    }

    /// The list was opened: everything is seen, and no banner is due.
    pub fn seen(&mut self) {
        self.unseen = 0;
        self.waited = 0;
        self.queue.clear();
        self.held.clear();
        self.banner = None;
        self.open.clear();
        self.full.clear();
        self.version += 1;
    }

    /// Everything on the list is seen (it's on screen).
    pub fn mark_seen(&mut self) {
        if self.unseen > 0 {
            self.unseen = 0;
            self.waited = 0;
            self.version += 1;
        }
    }

    /// The list as the island shows it: one group, every notification
    /// newest first, with no app of its own (its `app` is empty). None
    /// when the list is empty.
    pub fn groups(&self) -> Vec<Group> {
        if self.list.is_empty() {
            return Vec::new();
        }
        vec![Group {
            app: String::new(),
            items: (0..self.list.len()).collect(),
        }]
    }

    /// Unfold a group on the list, or fold it back.
    pub fn toggle_group(&mut self, app: &str) {
        match self.open.iter().position(|a| a == app) {
            Some(i) => {
                self.open.remove(i);
            }
            None => self.open.push(app.to_owned()),
        }
        self.version += 1;
    }

    /// Whether a group is unfolded.
    pub fn is_open(&self, app: &str) -> bool {
        self.open.iter().any(|a| a == app)
    }

    /// Open a notification to its whole text, or back to its first lines.
    pub fn toggle_full(&mut self, key: u64) {
        match self.full.iter().position(|k| *k == key) {
            Some(i) => {
                self.full.remove(i);
            }
            None => self.full.push(key),
        }
        self.version += 1;
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.seen();
    }

    pub fn toggle_dnd(&mut self) {
        self.set_dnd(!self.dnd);
    }

    pub fn set_dnd(&mut self, on: bool) {
        if on == self.dnd {
            return;
        }
        self.dnd = on;
        if self.dnd {
            self.waited = 0;
            self.queue.clear();
            self.banner = None;
        }
        self.version += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn do_not_disturb_drops_the_banners_waiting() {
        let mut t = Tray::default();
        let now = Instant::now();
        t.add(Notice::example("Discord", "Ana", "hi"), now, false);
        let v = t.version;
        t.set_dnd(true);
        assert!(t.dnd && t.banner(now, false).is_none());
        assert!(t.version > v);
        let v = t.version;
        t.set_dnd(true);
        assert_eq!(t.version, v, "no change, nothing to redraw");
        t.toggle_dnd();
        assert!(!t.dnd);
    }

    /// What the pill says itself is on the list, unseen, with no banner;
    /// unless it never got to say it.
    #[test]
    fn a_moment_s_notification_has_a_banner_only_if_it_was_missed() {
        let now = Instant::now();
        let mut t = Tray::default();
        let mut n = Notice::example("notify-send", "Sauron", "Sprint done.");
        n.moment = Some(7);
        t.add(n, now, true);
        assert!(t.banner(now, false).is_none());
        assert_eq!((t.list.len(), t.unseen), (1, 1));
        t.raise(7, now);
        assert!(t.banner(now, false).is_none(), "GNOME showed it");
        t.hold(7);
        t.raise(8, now);
        assert!(t.banner(now, false).is_none(), "another's");
        t.raise(7, now);
        assert_eq!(t.banner(now, false).unwrap().title, "Sauron");
        assert_eq!((t.list.len(), t.unseen), (1, 1), "still once on the list");
    }

    #[test]
    fn a_banner_s_light_runs_once_and_not_for_the_same_app_again() {
        let ms = Duration::from_millis;
        let now = Instant::now();
        let mut t = Tray::default();
        let note = |app: &str| Notice::example(app, "Hi", "there");
        t.add(note("Discord"), now, false);
        // Covered at first: it starts once it's seen.
        assert_eq!(t.light(now + ms(300), false), None);
        assert_eq!(t.light(now + ms(500), true).unwrap().level, 0.);
        let full = t.light(now + ms(1000), true).unwrap();
        assert!(full.level > 0.95);
        assert_eq!(full.tones[0], note("Discord").tone);
        // An update leaves it be; under a question it goes on by itself.
        let mut update = note("Discord");
        update.replaces = Some(t.list[0].key);
        t.add(update, now + ms(1100), false);
        assert!(t.light(now + ms(1200), false).unwrap().level > 0.9);
        assert_eq!(t.light(now + ms(2500), true), None);
        assert_eq!(t.light(now + ms(2600), true), None, "never again");
        // The next one, of the same app: none. Another app's: less.
        t.add(note("Discord"), now + ms(2600), false);
        t.add(note("Zen"), now + ms(2600), false);
        t.skip(now + ms(3000));
        assert_eq!(t.light(now + ms(3000), true), None);
        t.skip(now + ms(3000));
        assert_eq!(t.light(now + ms(3000), true).unwrap().level, 0.);
        let next = t.light(now + ms(3300), true).unwrap().level;
        assert!((0.4..=0.5).contains(&next), "{next}");
        assert_eq!(t.light(now + ms(4000), true), None);
        // Much later, the same app's is lit again.
        t.skip(now + ms(5000));
        let later = now + Duration::from_secs(90);
        t.add(note("Zen"), later, false);
        assert!(t.light(later, true).is_some());
    }

    #[test]
    fn banners_queue_up_and_fold_back() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Mail", "One", ""), now, false);
        t.add(Notice::example("Chat", "Two", ""), now, false);
        assert_eq!(t.banner(now, false).unwrap().title, "One");
        assert_eq!(t.waiting(), 1);
        assert_eq!(t.unseen, 2);
        // The pointer over it keeps it.
        let late = now + HOLD + Duration::from_millis(10);
        assert_eq!(
            t.banner(now + HOLD - Duration::from_millis(10), true)
                .unwrap()
                .title,
            "One"
        );
        assert_eq!(t.banner(late, false).unwrap().title, "One");
        let later = late + AFTER_HOVER;
        assert_eq!(t.banner(later, false).unwrap().title, "Two");
        assert_eq!(t.banner(later + NEXT_HOLD, false), None);
        assert_eq!(t.list.len(), 2, "they stay in the list");
    }

    #[test]
    fn opening_the_list_sees_them_and_quiet_ones_only_count() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Mail", "One", ""), now, true);
        assert_eq!(t.banner(now, false), None, "a card was open");
        assert_eq!(t.unseen, 1);
        t.toggle_dnd();
        t.add(Notice::example("Mail", "Two", ""), now, false);
        assert_eq!(t.banner(now, false), None, "do not disturb");
        assert_eq!(t.unseen, 2);
        t.seen();
        assert_eq!(t.unseen, 0);
        t.add(Notice::example("Mail", "Three", ""), now, true);
        t.clear();
        assert!(t.list.is_empty());
    }

    #[test]
    fn an_update_replaces_only_its_own() {
        let now = Instant::now();
        let mut t = Tray::default();
        let download = Notice::example("Zen", "10%", "");
        let key = download.key;
        t.add(download, now, false);
        t.add(Notice::example("Zen", "Tab crashed", ""), now, false);
        let mut n = Notice::example("Zen", "60%", "");
        n.replaces = Some(key);
        t.add(n, now, false);
        let titles: Vec<_> = t.list.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, ["Tab crashed", "60%"], "the other one stays");
        assert_eq!(t.unseen, 2);
        assert_eq!(t.banner(now, false).unwrap().title, "60%");
        assert_eq!(t.waiting(), 1);
        // One the island never had (or no longer has) is a new one.
        let mut n = Notice::example("Zen", "Done", "");
        n.replaces = Some(9_999_999);
        t.add(n, now, true);
        assert_eq!(t.list.len(), 3);
    }

    /// `title` in the place of the newest one, at `at`: its banner's title,
    /// if it has one.
    fn update(t: &mut Tray, title: &str, at: Instant, quiet: bool) -> Option<String> {
        let mut n = Notice::example("Zen", title, "");
        n.replaces = Some(t.list[0].key);
        t.add(n, at, quiet);
        t.banner(at, false).map(|b| b.title.clone())
    }

    #[test]
    fn frequent_updates_do_not_bring_banner_after_banner() {
        let secs = Duration::from_secs;
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Zen", "0%", ""), now, false);
        t.add(Notice::example("Mail", "One", ""), now, true);
        t.list.swap(0, 1);
        // A download, each second for a minute: its first banner alone.
        for i in 1..=60 {
            let shown = update(&mut t, &format!("{i}%"), now + secs(i), false);
            assert_eq!(shown.is_some(), i < 5, "{i} s");
        }
        assert_eq!((t.list.len(), t.unseen), (2, 2));
        assert_eq!(t.list[0].title, "60%");
        // Quiet for a while, then again: a banner.
        let shown = update(&mut t, "Unpacked", now + secs(80), false);
        assert_eq!(shown.as_deref(), Some("Unpacked"));
    }

    #[test]
    fn updates_of_one_never_listed_do_not_bring_banner_after_banner() {
        let now = Instant::now();
        let mut t = Tray::default();
        // The volume, each second.
        let (mut key, mut banners) = (None, 0);
        for i in 0..30 {
            let at = now + Duration::from_secs(i);
            let mut n = Notice::example("Volume", &i.to_string(), "");
            (n.transient, n.replaces) = (true, key);
            key = Some(n.key);
            let had = t.banner(at, false).is_some();
            t.add(n, at, false);
            banners += usize::from(!had && t.banner(at, false).is_some());
        }
        assert_eq!((banners, t.list.len(), t.unseen), (1, 0, 0));
    }

    #[test]
    fn the_same_words_again_are_unseen_without_a_banner() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let mut t = Tray::default();
        t.add(Notice::example("Zen", "Saved", ""), now, false);
        assert_eq!(t.banner(later, false), None);
        t.seen();
        assert_eq!(update(&mut t, "Saved", later, false), None);
        assert_eq!((t.list.len(), t.unseen), (1, 1));
    }

    #[test]
    fn an_update_that_comes_back_keeps_to_quiet_and_do_not_disturb() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        for dnd in [false, true] {
            let mut t = Tray::default();
            t.add(Notice::example("Zen", "One", ""), now, true);
            t.seen();
            t.set_dnd(dnd);
            assert_eq!(update(&mut t, "Two", later, !dnd), None);
            assert_eq!((t.list.len(), t.unseen), (1, 1));
            // Still unseen, updated again: counted once.
            let again = later + Duration::from_secs(60);
            assert_eq!(update(&mut t, "Three", again, !dnd), None);
            assert_eq!((t.list.len(), t.unseen), (1, 1));
        }
    }

    #[test]
    fn an_update_gnome_shows_takes_its_banner_away() {
        let now = Instant::now();
        // On show, and waiting its turn.
        for waits in [false, true] {
            let mut t = Tray::default();
            let low = Notice::example("Claude", "Finished", "");
            let key = low.key;
            let other = Notice::example("Mail", "One", "");
            let (first, second) = if waits { (other, low) } else { (low, other) };
            t.add(first, now, false);
            t.add(second, now, false);
            let mut n = Notice::example("Claude", "Needs you", "");
            n.replaces = Some(key);
            n.banner = false;
            t.add(n, now, false);
            assert_eq!(t.banner(now, false).unwrap().title, "One");
            assert_eq!(t.waiting(), 0);
            assert_eq!((t.list.len(), t.unseen), (2, 2), "still on the list");
            assert!(t.list.iter().any(|n| n.title == "Needs you"));
        }
    }

    #[test]
    fn banners_wait_behind_an_alert_and_show_after_it() {
        let now = Instant::now();
        let mut t = Tray::default();
        // An alert is on the island all afternoon; messages come.
        t.add(Notice::example("Chat", "One", ""), now, false);
        t.add(Notice::example("Chat", "Two", ""), now, false);
        let mut at = now;
        while at < now + STALE * 3 {
            assert_eq!(t.banner_now(at, false, true, false), None);
            at += Duration::from_secs(1);
        }
        // The last pass with the alert on.
        assert_eq!(t.banner_now(at, false, true, false), None);
        // Answered: the first shows in full, the next after it.
        assert_eq!(t.banner_now(at, false, false, false).unwrap().title, "One");
        assert_eq!(t.countdown(at), Some(1.));
        let next = at + HOLD;
        assert_eq!(t.banner(next, false).unwrap().title, "Two");
        assert_eq!(t.banner(next + NEXT_HOLD, false), None);
        assert_eq!(t.unseen, 2, "still unseen on the list");
    }

    #[test]
    fn a_quiet_island_shows_no_banner_and_keeps_none_back() {
        let now = Instant::now();
        let mut t = Tray::default();
        // Come while the island was quiet: it only counts.
        t.add(Notice::example("Chat", "Quiet", ""), now, true);
        assert_eq!(t.banner_now(now, true, false, false), None);
        assert_eq!(t.banner_now(now, false, false, false), None);
        // Come while it can show one, then quiet again (a card opened).
        t.add(Notice::example("Chat", "Loud", ""), now, false);
        assert_eq!(t.banner_now(now, true, false, false), None);
        let shown = t.banner_now(now, false, false, false).unwrap();
        assert_eq!(shown.title, "Loud");
        assert_eq!(t.unseen, 2);
    }

    #[test]
    fn waiting_banners_are_capped_and_go_stale() {
        let now = Instant::now();
        let mut t = Tray::default();
        for i in 0..9 {
            t.add(Notice::example("Mail", &i.to_string(), ""), now, false);
        }
        assert_eq!(t.waiting(), WAIT_MOST, "the oldest waiting are dropped");
        assert_eq!(t.list.len(), 9, "all on the list");
        t.skip(now);
        assert_eq!(t.banner(now, false).unwrap().title, "4");
        // Long after, the rest are too old to show.
        t.skip(now + STALE + Duration::from_secs(1));
        assert_eq!(t.banner(now + STALE, false), None);
        assert_eq!(t.waiting(), 0);
    }

    #[test]
    fn transient_muted_and_do_not_disturb_ones() {
        let now = Instant::now();
        let mut t = Tray::default();
        let mut n = Notice::example("Files", "Copying", "");
        n.transient = true;
        t.add(n, now, false);
        assert_eq!(t.banner(now, false).unwrap().title, "Copying");
        assert!(t.list.is_empty() && t.unseen == 0, "not kept");
        let mut n = Notice::example("Chat", "Quiet", "");
        n.banner = false;
        t.add(n, now, false);
        assert_eq!((t.list.len(), t.waiting()), (1, 0), "list only");
        t.set_dnd(true);
        t.add(Notice::example("Chat", "Later", "words"), now, false);
        assert_eq!(t.banner(now, false), None, "no banner");
        assert_eq!(
            (t.list[0].title.as_str(), t.list[0].body.as_str()),
            ("Later", "words"),
            "kept whole, to read later"
        );
        assert_eq!(t.unseen, 2, "still counted");
        assert_eq!(t.waited, 1, "since it was on");
    }

    #[test]
    fn the_list_is_one_group_newest_first() {
        let now = Instant::now();
        let mut t = Tray::default();
        assert!(t.groups().is_empty());
        for (app, title) in [("Mail", "1"), ("Chat", "2"), ("Mail", "3"), ("Files", "4")] {
            t.add(Notice::example(app, title, ""), now, true);
        }
        let g = t.groups();
        assert_eq!(g.len(), 1);
        assert_eq!(
            (g[0].app.as_str(), &g[0].items[..]),
            ("", &[0, 1, 2, 3][..])
        );
        assert_eq!(t.list[0].title, "4", "newest first");
        t.toggle_group("Mail");
        t.toggle_group("Chat");
        assert!(
            t.is_open("Mail") && t.is_open("Chat"),
            "each folds on its own"
        );
        t.toggle_group("Chat");
        assert!(t.is_open("Mail") && !t.is_open("Chat"));
        let key = t.list[1].key();
        t.toggle_full(key);
        assert_eq!(t.full, [key]);
        assert_eq!(t.unseen, 4);
        t.clear();
        assert!(t.list.is_empty() && t.unseen == 0);
    }

    #[test]
    fn one_goes_by_its_key_and_its_app_can_take_it_back() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Mail", "One", ""), now, false);
        t.add(Notice::example("Chat", "Two", ""), now, false);
        t.add(Notice::example("Chat", "Three", ""), now, false);
        let (one, three) = (t.list[2].key(), t.list[0].key());
        t.toggle_group("Mail");
        t.toggle_full(one);
        // On show as the banner: the next one takes its place.
        assert_eq!(t.banner(now, false).unwrap().key(), one);
        t.remove(one, now);
        assert_eq!(t.banner(now, false).unwrap().title, "Two");
        assert!(t.find(one).is_none() && t.full.is_empty());
        assert!(!t.is_open("Mail"), "nothing of Mail's is left");
        assert_eq!((t.list.len(), t.unseen, t.waiting()), (2, 2, 1));
        t.remove(three, now);
        assert_eq!(t.waiting(), 0, "nor waiting");
        let v = t.version;
        t.remove(9_999_999, now);
        assert_eq!(t.list.len(), 1);
        assert!(t.version > v);
    }

    #[test]
    fn a_banner_counts_down_and_can_be_read_or_skipped() {
        let now = Instant::now();
        let mut t = Tray::default();
        t.add(Notice::example("Mail", "One", ""), now, false);
        t.add(Notice::example("Chat", "Two", ""), now, false);
        t.add(Notice::example("Chat", "Three", ""), now, false);
        assert_eq!(t.countdown(now), Some(1.));
        let half = t.countdown(now + HOLD / 2).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        // Next: the one after it, the first stays unread on the list.
        t.skip(now);
        assert_eq!(t.banner(now, false).unwrap().title, "Two");
        assert_eq!((t.list.len(), t.unseen), (3, 3));
        // Read: off the list, and on to the next.
        let two = t.banner(now, false).unwrap();
        t.read(&two, now);
        assert_eq!((t.list.len(), t.unseen), (2, 2));
        assert_eq!(t.banner(now, false).unwrap().title, "Three");
        t.skip(now);
        assert_eq!(t.banner(now, false), None);
        assert_eq!(t.countdown(now), None);
    }

    #[test]
    fn a_late_update_can_be_read() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut t = Tray::default();
        t.add(Notice::example("Zen", "Copying", ""), now, false);
        assert!(t.banner(now, false).is_some());
        let shown = update(&mut t, "Copy failed", now + ms(4100), false);
        assert_eq!(shown.as_deref(), Some("Copy failed"));
        let mut on_show = 0;
        while t.banner(now + ms(4100 + on_show), false).is_some() {
            on_show += 10;
        }
        assert!(on_show >= 1000, "shown for {on_show} ms only");
    }

    #[test]
    fn only_those_there_waited() {
        let now = Instant::now();
        // Case 1: two come in Do not disturb, one is taken back.
        let mut t = Tray::default();
        t.set_dnd(true);
        t.add(Notice::example("Chat", "One", ""), now, false);
        t.add(Notice::example("Chat", "Two", ""), now, false);
        t.remove(t.list[0].key(), now);
        t.set_dnd(false);
        let one = (t.waited, t.unseen, t.list.len());
        // Case 2: three unread from before, one download updating itself.
        let mut t = Tray::default();
        for i in 0..3 {
            t.add(Notice::example("Mail", &i.to_string(), ""), now, true);
        }
        t.set_dnd(true);
        t.add(Notice::example("Zen", "0%", ""), now, false);
        for i in 1..=4 {
            update(
                &mut t,
                &format!("{i}0%"),
                now + Duration::from_secs(i),
                false,
            );
        }
        t.set_dnd(false);
        let two = (t.waited, t.unseen, t.list.len());
        assert_eq!((one.0, two.0), (1, 1));
    }
}
