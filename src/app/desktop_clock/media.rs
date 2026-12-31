//! What's playing, from any player on the session bus (MPRIS: Spotify,
//! Firefox, Chrome, VLC and the rest), and its buttons. A small thread asks
//! the players once a second, and again right after a button is pressed.
use super::{
    browser_level::{is_browser, Levels, Set},
    covers::{beside, tones, Cover, Covers},
    notify::{
        files::read_plain,
        lineage,
        wire::{self, Kind, SmallValue},
    },
    turns::{By, Do, Rules, Said, Seen, Turn, Turns},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tiny_skia::Pixmap;
use tokio::sync::mpsc;
use zbus::zvariant::{ObjectPath, OwnedValue, Signature, Type, Value};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// The cover is kept this many pixels square.
const ART: u32 = 96;
/// A cover wider or taller than this isn't read: decoding it would take
/// long and much memory.
const ART_MOST: u32 = 2048;
/// How long a title, an artist and a player's name may be: longer text is
/// cut before anything reads it.
const TEXT_MOST: usize = 200;
const NAME_MOST: usize = 100;
/// How many of a track's artists are read.
const ARTISTS_MOST: usize = 8;
/// How big a cover file or download may be.
const ART_BYTES_MOST: u64 = 6 << 20;
/// How much memory decoding a cover may take.
const ART_ALLOC_MOST: u64 = 64 << 20;
/// The bars' colour when there's no cover to take it from.
const DEFAULT_TONE: [u8; 3] = [240, 153, 123];
/// How long a player may take to answer.
const CALL_WAIT: Duration = Duration::from_millis(800);
/// The largest answer read from a player, in bytes. A track's details are
/// a few KB; a cover sent inline (a `data:` address) a few MB. Larger is
/// no answer a player means: it isn't read.
const REPLY_MOST: usize = 8 << 20;
/// How often the players are asked, when nothing else wakes the thread.
const POLL: Duration = Duration::from_secs(1);
/// How far the position may stray from where it should be before it counts
/// as a jump (a seek).
const DRIFT_MOST: Duration = Duration::from_millis(1500);
/// How long a player is given to take in a button before it's asked again.
const SETTLE: Duration = Duration::from_millis(120);
/// After Next or Previous the player pressed is asked again this often, for
/// this long: its new song, and the song's cover, show as soon as it says.
const HURRY: (Duration, Duration) = (SETTLE, Duration::from_millis(1500));
/// For a while after a seek, a smaller jump counts too: a short seek, or
/// one the player reports late, then shows as soon as it's read.
const DRIFT_AFTER_SEEK: (Duration, Duration) = (Duration::from_millis(250), Duration::from_secs(3));
/// The track id MPRIS gives when there's no track: `SetPosition` with it
/// does nothing.
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

/// `s` cut to `most` characters.
fn short(s: &str, most: usize) -> String {
    super::notify::cut(s, most).to_owned()
}

/// The track a player is on, as of `at`.
pub struct Playing {
    pub title: String,
    pub artist: String,
    /// The player's own name ("Spotify", "Mozilla Firefox").
    pub app: String,
    pub playing: bool,
    pub length: Option<Duration>,
    pub can_prev: bool,
    pub can_next: bool,
    /// Whether it can be paused (a live stream can't), or played again.
    pub can_toggle: bool,
    pub can_seek: bool,
    /// The cover, if the player gives one we can read.
    pub art: Option<Pixmap>,
    /// The cover's number, to see it change; 0 without one.
    pub cover: u64,
    /// The cover is still the last song's: this one's is being read.
    pub cover_waits: bool,
    /// The cover's colour, for the bars; the player's own without one.
    pub tone: [u8; 3],
    /// The three colours of its light.
    pub tones: [[u8; 3]; 3],
    /// The track's id, when the player gives one: some give every track
    /// the same.
    pub id: Option<String>,
    /// The player's volume, from 0 to 1, if it tells.
    pub volume: Option<f64>,
    /// Its name on the bus, to tell it among the players.
    pub player: String,
    /// Its desktop entry ("zen"), when it names one: its window's class.
    pub entry: Option<String>,
    /// It brings its own window up when asked.
    pub can_raise: bool,
    /// Why Sauron paused it ("Paused for your call"), while it does.
    pub held: Option<String>,
    position: Duration,
    at: Instant,
}

/// A player on the bus, for its chip on the media card.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    /// Its name on the bus.
    pub name: String,
    /// Its own name ("Spotify").
    pub app: String,
    pub playing: bool,
    /// The colour of its chip.
    pub tone: [u8; 3],
}

impl Playing {
    /// Where in the track it is now: it moves on while playing.
    pub fn position(&self, now: Instant) -> Duration {
        let p = if self.playing {
            self.position + now.saturating_duration_since(self.at)
        } else {
            self.position
        };
        self.length.map_or(p, |l| p.min(l))
    }

    /// Whether this is another song than `was`, of the same player. An
    /// artist that only comes later is still the same song; one with no
    /// title yet isn't one.
    pub fn new_song(&self, was: &Playing) -> bool {
        let differ = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && a != b;
        self.player == was.player
            && !self.title.is_empty()
            && (self.title != was.title
                || differ(&self.artist, &was.artist)
                || self.id.is_some() && was.id.is_some() && self.id != was.id)
    }

    /// This track from its start.
    #[cfg(test)]
    pub fn starting(mut self, at: Instant) -> Self {
        self.position = Duration::ZERO;
        self.at = at;
        self
    }

    /// A made-up track, for the preview in Settings and the tests: playing,
    /// 1:12 into 3:43, with every button.
    pub fn example(at: Instant) -> Self {
        Self {
            title: "Night static".into(),
            artist: "Lumen Drive".into(),
            app: "Spotify".into(),
            playing: true,
            length: Some(Duration::from_secs(223)),
            can_prev: true,
            can_toggle: true,
            can_next: true,
            can_seek: true,
            art: None,
            cover: 0,
            cover_waits: false,
            tone: DEFAULT_TONE,
            tones: beside(DEFAULT_TONE),
            id: None,
            volume: Some(0.7),
            player: format!("{PREFIX}spotify"),
            entry: Some("spotify".into()),
            can_raise: true,
            held: None,
            position: Duration::from_secs(72),
            at,
        }
    }
}

/// The buttons.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Toggle,
    Previous,
    Next,
    /// Jump to this point of the track.
    Seek(Duration),
    /// Show this player (by its name on the bus), playing or not.
    Pick(String),
    /// Set the player's volume, from 0 to 1.
    Volume(f64),
    /// Ask this player (by its name on the bus) to bring its window up.
    Raise(String),
    /// When music pauses by itself, as Settings has it.
    Rules(Rules),
}

#[derive(Default)]
struct Shared {
    version: u64,
    now: Option<Arc<Playing>>,
    players: Arc<Vec<Player>>,
    said: Option<(Instant, String)>,
    /// When it last paused them for a call (true), or a call ended and they
    /// came back.
    call: Option<(Instant, bool)>,
}

/// The link to the media thread. Dropping it ends the thread.
pub struct Media {
    shared: Arc<Mutex<Shared>>,
    commands: mpsc::UnboundedSender<Command>,
}

impl Media {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (commands, rx) = mpsc::unbounded_channel();
        let mine = shared.clone();
        let _ = std::thread::Builder::new()
            .name("media".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(watch(mine, rx));
            });
        Self { shared, commands }
    }

    /// What's playing now, and a number that changes whenever it does.
    pub fn latest(&self) -> (u64, Option<Arc<Playing>>) {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        (s.version, s.now.clone())
    }

    /// Every player that's playing or paused, by name.
    pub fn players(&self) -> Arc<Vec<Player>> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.players.clone()
    }

    /// What Sauron last did to the players by itself, and when.
    pub fn said(&self) -> Option<(Instant, String)> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.said.clone()
    }

    /// When it last paused them for a call (true), or brought them back
    /// after one: the pill says that one itself.
    pub fn call(&self) -> Option<(Instant, bool)> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.call
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Status {
    Playing,
    Paused,
    Stopped,
}

/// One player's state, read from its properties.
#[derive(Clone, Debug, Default, PartialEq)]
struct Read {
    title: String,
    artist: String,
    playing: bool,
    paused: bool,
    position: Duration,
    length: Option<Duration>,
    can_prev: bool,
    can_next: bool,
    can_seek: bool,
    /// It can't be paused (a live stream, say), or doesn't say it can't.
    no_pause: bool,
    id: Option<String>,
    art: Option<String>,
    volume: Option<f64>,
}

impl Read {
    fn status(&self) -> Status {
        match (self.playing, self.paused) {
            (true, _) => Status::Playing,
            (_, true) => Status::Paused,
            _ => Status::Stopped,
        }
    }
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        Value::Value(inner) => text(inner),
        _ => None,
    }
}

fn number(v: &Value) -> Option<i64> {
    match v {
        Value::I64(n) => Some(*n),
        Value::U64(n) => i64::try_from(*n).ok(),
        Value::I32(n) => Some(i64::from(*n)),
        Value::U32(n) => Some(i64::from(*n)),
        Value::F64(n) => Some(*n as i64),
        Value::Value(inner) => number(inner),
        _ => None,
    }
}

fn real(v: &Value) -> Option<f64> {
    match v {
        Value::F64(n) => Some(*n),
        Value::Value(inner) => real(inner),
        v => number(v).map(|n| n as f64),
    }
}

fn flag(v: Option<&OwnedValue>) -> bool {
    match v.map(|v| &**v) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Value(inner)) => matches!(&**inner, Value::Bool(true)),
        _ => false,
    }
}

fn micros(n: i64) -> Duration {
    Duration::from_micros(n.max(0) as u64)
}

/// A player's state from its `Player` properties.
fn read(props: &HashMap<String, OwnedValue>) -> Read {
    let status = props.get("PlaybackStatus").and_then(|v| text(v));
    let mut r = Read {
        playing: status.as_deref() == Some("Playing"),
        paused: status.as_deref() == Some("Paused"),
        position: micros(props.get("Position").and_then(|v| number(v)).unwrap_or(0)),
        can_prev: flag(props.get("CanGoPrevious")),
        can_next: flag(props.get("CanGoNext")),
        can_seek: flag(props.get("CanSeek")),
        no_pause: props.contains_key("CanPause") && !flag(props.get("CanPause")),
        volume: props
            .get("Volume")
            .and_then(|v| real(v))
            .map(|v| v.clamp(0., 1.)),
        ..Default::default()
    };
    let meta = props.get("Metadata").map(|v| &**v);
    let meta = match meta {
        Some(Value::Value(inner)) => &**inner,
        Some(v) => v,
        None => return r,
    };
    if let Value::Dict(d) = meta {
        for (k, v) in d.iter() {
            let Some(key) = text(k) else { continue };
            match key.as_str() {
                "xesam:title" => r.title = short(&text(v).unwrap_or_default(), TEXT_MOST),
                "xesam:artist" => {
                    let v = match v {
                        Value::Value(inner) => &**inner,
                        v => v,
                    };
                    let artist = match v {
                        Value::Array(a) => a
                            .inner()
                            .iter()
                            .take(ARTISTS_MOST)
                            .filter_map(|v| text(v).map(|t| short(&t, TEXT_MOST)))
                            .collect::<Vec<_>>()
                            .join(", "),
                        v => text(v).unwrap_or_default(),
                    };
                    r.artist = short(&artist, TEXT_MOST);
                }
                "mpris:length" => r.length = number(v).filter(|n| *n > 0).map(micros),
                "mpris:trackid" => r.id = text(v),
                "mpris:artUrl" => r.art = text(v).filter(|u| !u.is_empty()),
                _ => {}
            }
        }
    }
    r
}

/// Which player to show: the one picked on the card while it's there,
/// else the one already shown while it plays, else one that's playing,
/// else the one shown if it's paused, else a paused one. Stopped players
/// never show.
fn choose(found: &[(String, Status)], last: Option<&str>, picked: Option<&str>) -> Option<usize> {
    let is = |i: &usize, s: Status| found[*i].1 == s;
    let at = |l: Option<&str>| l.and_then(|l| found.iter().position(|(n, _)| n == l));
    let last = at(last);
    at(picked)
        .filter(|i| !is(i, Status::Stopped))
        .or_else(|| last.filter(|i| is(i, Status::Playing)))
        .or_else(|| (0..found.len()).find(|i| is(i, Status::Playing)))
        .or_else(|| last.filter(|i| is(i, Status::Paused)))
        .or_else(|| (0..found.len()).find(|i| is(i, Status::Paused)))
}

/// A player's chip colour, the same each time.
fn chip_tone(name: &str) -> [u8; 3] {
    use std::hash::{Hash, Hasher};
    const TONES: [[u8; 3]; 6] = [
        [232, 184, 74],
        [79, 134, 232],
        [67, 169, 127],
        [214, 96, 140],
        [72, 168, 200],
        [168, 124, 220],
    ];
    let mut h = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut h);
    TONES[(h.finish() % TONES.len() as u64) as usize]
}

/// "1:05", or "1:02:05" past an hour.
pub fn clock_time(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// `file:///a%20b.png` to `/a b.png`.
pub(super) fn file_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(out).into())
}

/// The cover's bytes: a local file, or over https (a few MB at most).
fn art_bytes(url: &str) -> Option<Vec<u8>> {
    if let Some(path) = file_path(url) {
        // Only a plain file, never waited on: a player may name a FIFO.
        return read_plain(&path, ART_BYTES_MOST);
    }
    if !url.starts_with("https://") {
        return None;
    }
    let out = sauron::tools::command("curl")
        .args([
            "--disable",
            "--fail",
            "--location",
            "--max-redirs",
            "3",
            "--silent",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "4",
            "--max-time",
            "8",
            "--max-filesize",
        ])
        .arg(ART_BYTES_MOST.to_string())
        .arg("--")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() as u64 <= ART_BYTES_MOST).then_some(out.stdout)
}

/// The cover cut square and made small, and its colours. Its size is read
/// first: one too big isn't decoded.
fn cover(bytes: &[u8]) -> Option<Cover> {
    let reader = || {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
    };
    let (w, h) = reader()?.into_dimensions().ok()?;
    if w > ART_MOST || h > ART_MOST {
        return None;
    }
    let mut decoder = reader()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(ART_MOST);
    limits.max_image_height = Some(ART_MOST);
    limits.max_alloc = Some(ART_ALLOC_MOST);
    decoder.limits(limits);
    let img = decoder.decode().ok()?.to_rgba8();
    let side = img.width().min(img.height());
    if side == 0 {
        return None;
    }
    let square = image::imageops::crop_imm(
        &img,
        (img.width() - side) / 2,
        (img.height() - side) / 2,
        side,
        side,
    )
    .to_image();
    let small = image::imageops::resize(&square, ART, ART, image::imageops::FilterType::Triangle);
    let tone = tone(&small);
    let shown = small.pixels().filter(|p| p.0[3] > 127);
    Some(Cover {
        pix: pixmap(&small)?,
        tone,
        tones: tones(shown.map(|p| [p.0[0], p.0[1], p.0[2]])).unwrap_or_else(|| beside(tone)),
    })
}

fn pixmap(img: &image::RgbaImage) -> Option<Pixmap> {
    let mut out = Pixmap::new(img.width(), img.height())?;
    for (o, p) in out
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(img.pixels())
    {
        let [r, g, b, a] = p.0;
        let times = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
        *o = [times(r), times(g), times(b), a];
    }
    Some(out)
}

/// The cover's most telling colour: its average, made richer and light
/// enough to read on the dark island.
fn tone(img: &image::RgbaImage) -> [u8; 3] {
    let mut sum = [0f32; 3];
    let mut weight = 0f32;
    for p in img.pixels() {
        let [r, g, b, _] = p.0.map(f32::from);
        // Colourful pixels count for more than greys.
        let w = 0.15 + (r.max(g).max(b) - r.min(g).min(b)) / 255.;
        for (s, v) in sum.iter_mut().zip([r, g, b]) {
            *s += v * w;
        }
        weight += w;
    }
    if weight <= 0. {
        return DEFAULT_TONE;
    }
    let avg = sum.map(|s| s / weight);
    let grey = (avg[0] + avg[1] + avg[2]) / 3.;
    let rich = avg.map(|v| grey + (v - grey) * 1.6);
    let bright = rich.iter().cloned().fold(0., f32::max).max(1.);
    let lift = (200. / bright).max(1.);
    rich.map(|v| (v * lift).clamp(40., 250.) as u8)
}

/// A cover read on its own thread, with its job's number.
type ArtDone = (u64, Option<Cover>);

/// Read a cover on its own thread: a slow server or a big picture never
/// holds up the buttons.
fn load_art(url: String, job: u64, done: mpsc::UnboundedSender<ArtDone>) {
    let _ = std::thread::Builder::new()
        .name("media-art".into())
        .spawn(move || {
            let _ = done.send((job, art_bytes(&url).and_then(|b| cover(&b))));
        });
}

/// Next or Previous was just pressed: the player asked again and again,
/// until its new song and the song's cover are known.
struct Hurry {
    player: String,
    /// Its song when the button was pressed.
    was: Read,
    next: Instant,
    until: Instant,
}

impl Hurry {
    /// The player pressed read as `r`. Between two songs it may be stopped
    /// for a moment, or have no title: then it's still as `last` read.
    /// Returns whether there's no more to wait for.
    fn look(&self, r: &mut Read, last: Option<&Read>) -> bool {
        if r.status() == Status::Stopped || r.title.is_empty() {
            if let Some(last) = last {
                r.clone_from(last);
            }
            return false;
        }
        let song = |r: &Read| (r.id.clone(), r.title.clone());
        song(r) != song(&self.was) && r.art.is_some() && r.art != self.was.art
    }
}

/// What woke the media thread.
enum Woke {
    Command(Option<Command>),
    Art(Option<ArtDone>),
    /// The microphone is in use, or free, as this listener hears it.
    Mic(u64, bool),
    Time,
}

/// How a player answered.
enum Reply {
    /// In time, and small enough to read.
    Answer(zbus::Message),
    /// With an error (or an answer too large to read).
    Refused,
    /// Not in time: it may still do it.
    Silent,
}

/// Ask a player, and how it answered.
async fn ask<B>(
    bus: &zbus::Connection,
    to: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> Reply
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    match tokio::time::timeout(
        CALL_WAIT,
        bus.call_method(Some(to), path, Some(iface), method, body),
    )
    .await
    {
        Err(_) => Reply::Silent,
        Ok(Ok(m)) if m.body().len() <= REPLY_MOST => Reply::Answer(m),
        Ok(_) => Reply::Refused,
    }
}

/// Ask a player, and its answer if it came in time and isn't too large to
/// read.
async fn call<B>(
    bus: &zbus::Connection,
    to: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> Option<zbus::Message>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    match ask(bus, to, path, iface, method, body).await {
        Reply::Answer(m) => Some(m),
        _ => None,
    }
}

/// A player's properties, only those read: the rest (and any large byte
/// list a player puts in its track's details) are stepped over without
/// being kept (see `notify::wire`).
struct Props(HashMap<String, OwnedValue>);

/// The properties `read` looks at.
fn prop_kind(key: &str) -> Kind {
    match key {
        "PlaybackStatus" | "Position" | "CanGoPrevious" | "CanGoNext" | "CanSeek" | "CanPause"
        | "Volume" | "Metadata" => Kind::Value,
        _ => Kind::Skip,
    }
}

impl Type for Props {
    const SIGNATURE: &'static Signature = wire::FIELDS;
}

impl<'de> serde::Deserialize<'de> for Props {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        wire::fields(d, prop_kind).map(|f| Self(f.values))
    }
}

/// The players on the bus; None when the bus doesn't answer.
async fn players(bus: &zbus::Connection) -> Option<Vec<String>> {
    let m = call(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListNames",
        &(),
    )
    .await?;
    let mut names: Vec<String> = m
        .body()
        .deserialize::<Vec<String>>()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n.starts_with(PREFIX))
        .collect();
    names.sort();
    without_proxies(&mut names);
    Some(names)
}

/// Leaves out those that only speak for another player there: it would be
/// paused for itself.
fn without_proxies(names: &mut Vec<String>) {
    names.retain(|n| n != "org.mpris.MediaPlayer2.playerctld");
    let browser = names
        .iter()
        .any(|n| n.strip_prefix(PREFIX).is_some_and(is_browser));
    if browser {
        names.retain(|n| n != "org.mpris.MediaPlayer2.plasma-browser-integration");
    }
}

/// Leaves out a player's second name (VLC has two with its D-Bus control
/// on): the same process with the same track. One process may have several
/// players, as those of a phone.
async fn without_twins(bus: &zbus::Connection, found: &mut Vec<(String, Read)>) {
    let mut i = 1;
    while i < found.len() {
        let twin = found[..i]
            .iter()
            .find(|(_, before)| same_track(before, &found[i].1));
        let twin = match twin {
            Some((name, _)) => {
                let pid = owner(bus, name).await;
                pid.is_some() && pid == owner(bus, &found[i].0).await
            }
            None => false,
        };
        if twin {
            found.remove(i);
        } else {
            i += 1;
        }
    }
}

fn same_track(a: &Read, b: &Read) -> bool {
    !a.title.is_empty() && (&a.title, &a.artist, a.length) == (&b.title, &b.artist, b.length)
}

/// How long a player's name may be in the pill's words.
const SAID_NAME: usize = 18;

/// What the island says Sauron did, with each player's own name.
fn words<'a>(said: &Said, app: impl Fn(&String) -> &'a str) -> String {
    let name = |n: &String| match app(n) {
        "" => "Music".to_owned(),
        app => short(app, SAID_NAME),
    };
    match said {
        Said::ForCall => "Paused for your call".into(),
        Said::AfterCall => "Music resumed".into(),
        Said::Paused(one) if one.len() == 1 => format!("{} paused", name(&one[0])),
        Said::Paused(many) => format!("{} players paused", many.len()),
        Said::Resumed(one) => format!("{} resumed", name(one)),
    }
}

async fn properties(bus: &zbus::Connection, name: &str) -> Option<HashMap<String, OwnedValue>> {
    let m = call(
        bus,
        name,
        PATH,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        &(PLAYER,),
    )
    .await?;
    m.body().deserialize::<Props>().ok().map(|p| p.0)
}

/// What a player says of itself: read once.
#[derive(Clone, Debug, Default)]
struct About {
    app: String,
    entry: Option<String>,
    can_raise: bool,
    /// The process behind it, for its place in the sound mixer.
    pid: Option<u32>,
}

/// One of the player's own properties, not of what it plays.
async fn own_property(bus: &zbus::Connection, name: &str, property: &str) -> Option<OwnedValue> {
    let m = call(
        bus,
        name,
        PATH,
        "org.freedesktop.DBus.Properties",
        "Get",
        &(ROOT, property),
    )
    .await?;
    m.body().deserialize::<SmallValue>().ok()?.0
}

/// The process that owns a name on the bus.
async fn owner(bus: &zbus::Connection, name: &str) -> Option<u32> {
    let m = call(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetConnectionUnixProcessID",
        &(name,),
    )
    .await?;
    m.body().deserialize::<u32>().ok()
}

/// Whether process `pid` is `app`, or one of its own (Chrome plays from a
/// process of its own): not another program it started.
fn of_app(pid: u32, app: u32) -> bool {
    let exe = |pid: u32| std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    pid == app || lineage(pid).contains(&app) && exe(pid).is_some() && exe(pid) == exe(app)
}

/// How long the sound mixer may take to answer, and how long it's left
/// alone when it didn't.
const MIXER_WAIT: Duration = Duration::from_secs(1);
const MIXER_REST: Duration = Duration::from_secs(10);

/// The browsers' levels in the sound mixer, asked for off this thread.
#[derive(Default)]
struct Mixer {
    levels: Levels,
    /// It didn't answer: not asked again before this.
    rest: Option<Instant>,
}

impl Mixer {
    /// Run `work` with the mixer. None when it doesn't answer.
    async fn ask<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Option<T> + Send + 'static,
    ) -> Option<T> {
        if self.rest.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let done = tokio::task::spawn_blocking(work);
        let got = match tokio::time::timeout(MIXER_WAIT, done).await {
            Ok(done) => done.ok().flatten(),
            Err(_) => None,
        };
        self.rest = got.is_none().then(|| Instant::now() + MIXER_REST);
        got
    }

    async fn apply(&mut self, set: Vec<Set>) {
        if !set.is_empty() {
            self.ask(move || {
                set.iter()
                    .for_each(|(p, v)| sauron::devices::set_level(p, *v));
                Some(())
            })
            .await;
        }
    }

    /// Browser `name`'s volume, run by process `pid`: its level in the
    /// mixer, or what it says itself (`said`) when it isn't found there.
    async fn volume(
        &mut self,
        name: &str,
        pid: Option<u32>,
        playing: bool,
        said: Option<f64>,
    ) -> Option<f64> {
        let Some(app) = pid else { return said };
        let own = self
            .ask(move || {
                let mut all = sauron::devices::playing_now()?;
                all.retain(|p| p.pid.is_some_and(|pid| of_app(pid, app)));
                Some(all)
            })
            .await;
        let answered = own.is_some();
        if let Some(own) = own {
            let set = self.levels.look(name, own);
            self.apply(set).await;
        }
        // Paused with nothing in the mixer yet, its level isn't known.
        let level = self.levels.level(name);
        level.or(said.filter(|_| playing || !answered))
    }

    /// Set browser `name`'s volume; false when it isn't in the mixer.
    async fn set(&mut self, name: &str, v: f64) -> bool {
        match self.levels.set(name, v) {
            Some(set) => {
                self.apply(set).await;
                true
            }
            None => false,
        }
    }
}

async fn about(bus: &zbus::Connection, name: &str) -> About {
    let app = identity(bus, name).await;
    let entry = own_property(bus, name, "DesktopEntry").await;
    let can_raise = own_property(bus, name, "CanRaise").await;
    let pid = owner(bus, name).await;
    About {
        app,
        entry: entry
            .and_then(|v| text(&v))
            .map(|s| short(&s, NAME_MOST))
            .filter(|s| !s.is_empty()),
        can_raise: can_raise.is_some_and(|v| matches!(&*v, Value::Bool(true))),
        pid,
    }
}

async fn identity(bus: &zbus::Connection, name: &str) -> String {
    let fallback = || {
        let short = name.trim_start_matches(PREFIX);
        let short = short.split('.').next().unwrap_or(short);
        let mut c = short.chars();
        c.next()
            .map(|f| f.to_uppercase().chain(c).collect())
            .unwrap_or_default()
    };
    own_property(bus, name, "Identity")
        .await
        .and_then(|v| text(&v))
        .map(|s| short(&s, NAME_MOST))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(fallback)
}

/// The track id `SetPosition` takes: an object path, and not the one for
/// no track. Players that give another kind of id (Spotify's
/// `spotify:track:…`) are moved by `Seek` instead.
fn track_path(id: Option<&str>) -> Option<ObjectPath<'_>> {
    id.filter(|i| *i != NO_TRACK)
        .and_then(|i| ObjectPath::try_from(i).ok())
}

/// How far `Seek` moves, in microseconds, from `at` to `to`.
fn seek_by(to: Duration, at: Duration) -> i64 {
    let us = |d: Duration| d.as_micros().min(i64::MAX as u128) as i64;
    us(to) - us(at)
}

/// Where the player says it is now, asked just before a relative seek.
async fn position_now(bus: &zbus::Connection, name: &str) -> Option<Duration> {
    let m = call(
        bus,
        name,
        PATH,
        "org.freedesktop.DBus.Properties",
        "Get",
        &(PLAYER, "Position"),
    )
    .await?;
    let v = m.body().deserialize::<SmallValue>().ok()?.0?;
    number(&v).map(micros)
}

async fn act(bus: &zbus::Connection, name: &str, r: &Read, command: Command) {
    match command {
        Command::Toggle => {
            call(bus, name, PATH, PLAYER, "PlayPause", &()).await;
        }
        Command::Previous => {
            call(bus, name, PATH, PLAYER, "Previous", &()).await;
        }
        Command::Next => {
            call(bus, name, PATH, PLAYER, "Next", &()).await;
        }
        // To a point of the track: `SetPosition` with the track's id says
        // where, exactly. Without an id it can take, or if the player
        // refuses it, `Seek` moves by the distance from where the player
        // says it is right then. A player that answers late may still
        // have done it: it isn't moved a second time.
        Command::Seek(to) => {
            let us = to.as_micros().min(i64::MAX as u128) as i64;
            let set = match track_path(r.id.as_deref()) {
                Some(id) => ask(bus, name, PATH, PLAYER, "SetPosition", &(id, us)).await,
                None => Reply::Refused,
            };
            if matches!(set, Reply::Refused) {
                let at = position_now(bus, name).await.unwrap_or(r.position);
                call(bus, name, PATH, PLAYER, "Seek", &(seek_by(to, at),)).await;
            }
        }
        Command::Volume(v) => {
            call(
                bus,
                name,
                PATH,
                "org.freedesktop.DBus.Properties",
                "Set",
                &(PLAYER, "Volume", Value::F64(v.clamp(0., 1.))),
            )
            .await;
        }
        Command::Raise(player) => {
            call(bus, &player, PATH, ROOT, "Raise", &()).await;
        }
        // Picking a player, and the rules, are the watcher's own business.
        Command::Pick(_) | Command::Rules(_) => {}
    }
}

/// The commands waiting, as the player is to hear them: only the latest
/// volume and the latest seek (a drag or the wheel sends many, and only
/// where it ended matters), the rest in order.
fn coalesce(batch: Vec<Command>) -> Vec<Command> {
    let mut out: Vec<Command> = Vec::new();
    for c in batch {
        out.retain(|o| {
            !matches!(
                (o, &c),
                (Command::Volume(_), Command::Volume(_)) | (Command::Seek(_), Command::Seek(_))
            )
        });
        out.push(c);
    }
    out
}

async fn watch(shared: Arc<Mutex<Shared>>, mut commands: mpsc::UnboundedReceiver<Command>) {
    let Ok(bus) = zbus::Connection::session().await else {
        // No session bus: nothing will ever play. Wait for the end.
        while commands.recv().await.is_some() {}
        return;
    };
    let mut shown: Option<String> = None;
    // The player picked by its chip, kept while it's there.
    let mut picked: Option<String> = None;
    let mut names: HashMap<String, About> = HashMap::new();
    let mut covers = Covers::default();
    let (art_tx, mut art_rx) = mpsc::unbounded_channel::<ArtDone>();
    let mut arrived: Option<ArtDone> = None;
    // Each player as last read, and when; when they're all asked again, and
    // the one asked sooner, just after Next or Previous.
    let mut found: Vec<(String, Read)> = Vec::new();
    let mut found_at = Instant::now();
    let mut all_at = Instant::now();
    let mut hurry: Option<Hurry> = None;
    let mut last: Option<(String, Read, Instant)> = None;
    // When the last seek was sent: for a while a smaller jump shows.
    let mut seeked: Option<Instant> = None;
    // When music pauses by itself: the rules (none until Settings are
    // known), and the microphone listened to for calls. One replaced may
    // still have a word on its way: each has a number.
    let mut turns = Turns::default();
    let mut rules = Rules::default();
    let (mic_tx, mut mic_rx) = mpsc::unbounded_channel::<(u64, bool)>();
    let mut listener = 0u64;
    let mut calls: Option<sauron::devices::CallWatch> = None;
    let mut last_held: Option<String> = None;
    let mut mixer = Mixer::default();
    loop {
        let mut new_art = false;
        while let Some((job, cover)) = arrived.take().or_else(|| art_rx.try_recv().ok()) {
            new_art |= covers.read(job, cover);
        }
        new_art |= covers.tick(Instant::now());
        hurry = hurry.filter(|h| Instant::now() < h.until);
        // The last answers, as they'd be now.
        let last_read = |found: &[(String, Read)], name: &str| {
            let r = found
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, r)| r.clone());
            r.map(|mut r| {
                r.position += if r.playing {
                    found_at.elapsed()
                } else {
                    Duration::ZERO
                };
                r
            })
        };
        let held_back = hurry.as_ref().and_then(|h| last_read(&found, &h.player));
        let mut silent = Vec::new();
        let mut truly = Vec::new();
        let mut listed = false;
        let all = Instant::now() >= all_at;
        if all {
            found.clear();
            let on_bus = players(&bus).await;
            listed = on_bus.is_some();
            for name in on_bus.unwrap_or_default() {
                match properties(&bus, &name).await {
                    Some(props) => found.push((name, read(&props))),
                    None => silent.push(name),
                }
            }
            without_twins(&bus, &mut found).await;
            truly = found
                .iter()
                .map(|(n, r)| (n.clone(), r.playing, !r.no_pause))
                .collect();
        } else {
            // Only the player just pressed, if it's its time: the others
            // are as they were.
            for i in 0..found.len() {
                if let Some(r) = last_read(&found, &found[i].0) {
                    found[i].1 = r;
                }
            }
            if let Some(h) = hurry.as_ref().filter(|h| Instant::now() >= h.next) {
                let props = properties(&bus, &h.player).await;
                let one = found.iter_mut().find(|(n, _)| *n == h.player);
                if let Some((props, (name, r))) = props.zip(one) {
                    // A browser's volume stays its level in the mixer.
                    let volume = r.volume;
                    *r = read(&props);
                    if name.strip_prefix(PREFIX).is_some_and(is_browser) {
                        r.volume = volume;
                    }
                }
            }
        }
        found_at = Instant::now();
        if let Some(h) = &mut hurry {
            let one = found.iter_mut().find(|(n, _)| *n == h.player);
            let done = one.is_some_and(|(_, r)| h.look(r, held_back.as_ref()));
            h.next = Instant::now() + HURRY.0;
            if done {
                hurry = None;
            }
        }
        // Who pauses for whom, and who comes back. Not when the bus itself
        // didn't answer: the players aren't gone.
        let turn = if listed {
            let answered = truly.iter().map(|(name, playing, can_pause)| Seen {
                name,
                playing: Some(*playing),
                can_pause: *can_pause,
            });
            let silent = silent.iter().map(|name| Seen {
                name,
                playing: None,
                can_pause: false,
            });
            let seen: Vec<Seen> = answered.chain(silent).collect();
            turns.look(rules, &seen, Instant::now())
        } else {
            Turn::default()
        };
        for act in &turn.acts {
            let (name, method) = match act {
                Do::Pause(name) => (name, "Pause"),
                Do::Play(name) => (name, "Play"),
            };
            call(&bus, name, PATH, PLAYER, method, &()).await;
        }
        // What's just been started is what shows.
        if let Some(name) = turn.started {
            if picked.as_ref() != Some(&name) {
                picked = None;
            }
            shown = Some(name);
        }
        let statuses: Vec<_> = found.iter().map(|(n, r)| (n.clone(), r.status())).collect();
        if picked.as_ref().is_some_and(|p| {
            !statuses
                .iter()
                .any(|(n, s)| n == p && *s != Status::Stopped)
        }) {
            picked = None;
        }
        let pick = choose(&statuses, shown.as_deref(), picked.as_deref());
        shown = pick.map(|i| found[i].0.clone());
        let now = Instant::now();
        // Every player worth a chip, with its own name.
        let mut list = Vec::new();
        for (name, r) in &found {
            if r.status() == Status::Stopped {
                continue;
            }
            if !names.contains_key(name) {
                let id = about(&bus, name).await;
                names.insert(name.clone(), id);
            }
            list.push(Player {
                name: name.clone(),
                app: names.get(name).map(|a| a.app.clone()).unwrap_or_default(),
                playing: r.playing,
                tone: chip_tone(name),
            });
        }
        let call = match turn.said {
            Some(Said::ForCall) => Some((now, true)),
            Some(Said::AfterCall) => Some((now, false)),
            _ => None,
        };
        let said = turn.said.map(|said| {
            let app = |n: &String| names.get(n).map(|a| a.app.as_str()).unwrap_or_default();
            words(&said, app)
        });
        {
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(said) = said {
                s.said = Some((now, said));
                s.call = call.or(s.call);
                s.version += 1;
            }
            if *s.players != list {
                s.players = Arc::new(list);
                s.version += 1;
            }
        }
        // A browser's volume is its level in the sound mixer.
        if listed {
            let there = |name: &str| {
                silent
                    .iter()
                    .chain(found.iter().map(|(n, _)| n))
                    .any(|n| n == name)
            };
            mixer.levels.keep(there);
        }
        if let Some((name, r)) = pick.filter(|_| all).map(|i| &mut found[i]) {
            if name.strip_prefix(PREFIX).is_some_and(is_browser) {
                let pid = names.get(name).and_then(|a| a.pid);
                r.volume = mixer.volume(name, pid, r.playing, r.volume).await;
            }
        }
        let next = match pick {
            Some(i) => {
                let (name, r) = &found[i];
                if !names.contains_key(name) {
                    let id = about(&bus, name).await;
                    names.insert(name.clone(), id);
                }
                if let Some((url, job)) = covers.want(name, r.art.as_deref(), now) {
                    load_art(url, job, art_tx.clone());
                }
                Some((name.clone(), r.clone()))
            }
            None => None,
        };
        // Tell the island only about real changes: not the position moving
        // on as expected, but a jump (a seek, a new track) is one.
        let same = match (&last, &next) {
            (None, None) => true,
            (Some((ln, lr, at)), Some((n, r))) => {
                let expected = if lr.playing {
                    lr.position + now.saturating_duration_since(*at)
                } else {
                    lr.position
                };
                let drift = expected.abs_diff(r.position);
                let most = match seeked {
                    Some(at) if now.saturating_duration_since(at) < DRIFT_AFTER_SEEK.1 => {
                        DRIFT_AFTER_SEEK.0
                    }
                    _ => DRIFT_MOST,
                };
                ln == n
                    && Read {
                        position: Duration::ZERO,
                        ..lr.clone()
                    } == Read {
                        position: Duration::ZERO,
                        ..r.clone()
                    }
                    && drift < most
            }
            _ => false,
        };
        let held = next
            .as_ref()
            .and_then(|(name, _)| turns.held(name))
            .map(|by| match by {
                By::Call => "Paused for your call".to_owned(),
                By::Player(n) => match names.get(n).map(|a| a.app.as_str()) {
                    Some(app) if !app.is_empty() => format!("Paused for {app}"),
                    _ => "Paused for another player".to_owned(),
                },
            });
        if !same || new_art || held != last_held {
            last_held.clone_from(&held);
            let playing = next.as_ref().map(|(name, r)| {
                let own = chip_tone(name);
                let (cover, art, tone, tones) = match covers.shown() {
                    Some((n, c)) => (n, Some(c.pix.clone()), c.tone, c.tones),
                    None => (0, None, own, beside(own)),
                };
                let about = names.get(name).cloned().unwrap_or_default();
                Arc::new(Playing {
                    title: r.title.clone(),
                    artist: r.artist.clone(),
                    app: about.app,
                    playing: r.playing,
                    length: r.length,
                    can_prev: r.can_prev,
                    can_toggle: !(r.playing && r.no_pause),
                    can_next: r.can_next,
                    can_seek: r.can_seek && r.length.is_some(),
                    art,
                    cover,
                    cover_waits: covers.waiting(),
                    tone,
                    tones,
                    id: r.id.clone(),
                    volume: r.volume,
                    player: name.clone(),
                    entry: about.entry,
                    can_raise: about.can_raise,
                    held,
                    position: r.position,
                    at: now,
                })
            });
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.version += 1;
            s.now = playing;
            last = next.map(|(n, r)| (n, r, now));
        }
        if all {
            // Sooner when a player was just asked something, or one is
            // about to come back.
            let wait = if turn.acts.is_empty() {
                let next = turns.next().map(|at| at.saturating_duration_since(now));
                next.map_or(POLL, |n| n.clamp(SETTLE, POLL))
            } else {
                SETTLE
            };
            all_at = Instant::now() + wait;
        }
        // A button, a cover read, or a second gone.
        let woke = {
            use futures_util::future::{select, Either};
            let command = std::pin::pin!(commands.recv());
            let cover = std::pin::pin!(art_rx.recv());
            let mic = std::pin::pin!(mic_rx.recv());
            let soonest = [Some(all_at), hurry.as_ref().map(|h| h.next), covers.next()];
            let soonest = soonest.into_iter().flatten().min().unwrap_or(all_at);
            let wait = soonest.saturating_duration_since(Instant::now());
            match tokio::time::timeout(wait, select(select(command, cover), mic)).await {
                Err(_) => Woke::Time,
                Ok(Either::Left((Either::Left((c, _)), _))) => Woke::Command(c),
                Ok(Either::Left((Either::Right((a, _)), _))) => Woke::Art(a),
                Ok(Either::Right((m, _))) => m.map_or(Woke::Time, |(id, on)| Woke::Mic(id, on)),
            }
        };
        match woke {
            Woke::Command(None) => return,
            Woke::Command(Some(first)) => {
                // Everything sent meanwhile, as one batch.
                let mut batch = vec![first];
                while let Ok(c) = commands.try_recv() {
                    batch.push(c);
                }
                let mut settle = false;
                for command in coalesce(batch) {
                    if let Command::Pick(name) = command {
                        picked = Some(name.clone());
                        shown = Some(name);
                        continue;
                    }
                    if let Command::Rules(new) = command {
                        if new.calls != calls.is_some() {
                            listener += 1;
                            let (tx, id) = (mic_tx.clone(), listener);
                            calls = new.calls.then(|| {
                                sauron::devices::watch_calls(move |on| {
                                    let _ = tx.send((id, on));
                                })
                            });
                            turns.deaf();
                        }
                        rules = new;
                        continue;
                    }
                    let Some((name, (_, r, at))) = shown.as_ref().zip(last.as_ref()) else {
                        continue;
                    };
                    // Where it should be right now, not when last read.
                    let mut r = r.clone();
                    if r.playing {
                        r.position += Instant::now().saturating_duration_since(*at);
                    }
                    if matches!(command, Command::Seek(_)) {
                        seeked = Some(Instant::now());
                    }
                    // A new volume needs no pause: it's read back at once.
                    // Coming up changes nothing of what plays.
                    settle |= !matches!(command, Command::Volume(_) | Command::Raise(_));
                    if let Command::Volume(v) = command {
                        if mixer.set(name, v).await {
                            continue;
                        }
                    }
                    let turns_song = matches!(command, Command::Previous | Command::Next);
                    act(&bus, name, &r, command).await;
                    if turns_song {
                        let at = Instant::now();
                        hurry = Some(Hurry {
                            player: name.clone(),
                            was: r,
                            next: at,
                            until: at + HURRY.1,
                        });
                    }
                }
                all_at = Instant::now();
                if settle {
                    // Give the player a moment to take it in.
                    tokio::time::sleep(SETTLE).await;
                }
            }
            Woke::Art(done) => arrived = done,
            Woke::Mic(id, on) => {
                if id == listener && calls.is_some() {
                    turns.mic(on, Instant::now());
                }
                all_at = Instant::now();
            }
            Woke::Time => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(status: &str, meta: HashMap<&str, Value<'static>>) -> HashMap<String, OwnedValue> {
        let mut p = HashMap::new();
        p.insert(
            "PlaybackStatus".into(),
            OwnedValue::try_from(Value::from(status.to_owned())).unwrap(),
        );
        p.insert(
            "Position".into(),
            OwnedValue::try_from(Value::from(72_000_000i64)).unwrap(),
        );
        p.insert(
            "CanGoNext".into(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        p.insert(
            "CanSeek".into(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        let meta: HashMap<String, Value<'static>> =
            meta.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        p.insert(
            "Metadata".into(),
            OwnedValue::try_from(Value::from(meta)).unwrap(),
        );
        p
    }

    #[test]
    fn a_player_s_properties_read_as_a_track() {
        let mut meta = HashMap::new();
        meta.insert("xesam:title", Value::from("Night static".to_owned()));
        meta.insert(
            "xesam:artist",
            Value::from(vec!["Lumen".to_owned(), "Drive".to_owned()]),
        );
        meta.insert("mpris:length", Value::from(223_000_000i64));
        meta.insert(
            "mpris:artUrl",
            Value::from("file:///tmp/a%20b.png".to_owned()),
        );
        meta.insert(
            "mpris:trackid",
            Value::from(ObjectPath::try_from("/org/mpris/track/7").unwrap()),
        );
        let r = read(&props("Playing", meta));
        assert_eq!(r.title, "Night static");
        assert_eq!(r.artist, "Lumen, Drive");
        assert!(r.playing && !r.paused);
        assert_eq!(r.position, Duration::from_secs(72));
        assert_eq!(r.length, Some(Duration::from_secs(223)));
        assert_eq!(r.id.as_deref(), Some("/org/mpris/track/7"));
        assert!(r.can_next && r.can_seek && !r.can_prev);
        assert_eq!(
            file_path(r.art.as_deref().unwrap()),
            Some("/tmp/a b.png".into())
        );
        // Without metadata it's still read, just empty.
        let r = read(&props("Paused", HashMap::new()));
        assert_eq!(r.status(), Status::Paused);
        assert_eq!(r.title, "");
        assert_eq!(r.volume, None);
        let mut p = props("Playing", HashMap::new());
        p.insert(
            "Volume".into(),
            OwnedValue::try_from(Value::from(0.4f64)).unwrap(),
        );
        assert_eq!(read(&p).volume, Some(0.4));
        assert_eq!(chip_tone("a"), chip_tone("a"));
    }

    #[test]
    fn a_new_song_is_told_from_the_same_one_again() {
        let t0 = Instant::now();
        let song = |title: &str, artist: &str, id: Option<&str>| {
            let mut p = Playing::example(t0);
            (p.title, p.artist) = (title.into(), artist.into());
            p.id = id.map(str::to_owned);
            p
        };
        let was = song("Intro", "Lumen", Some("/1"));
        assert!(!was.new_song(&was));
        let again = song("Intro", "Lumen", Some("/1")).starting(t0);
        assert!(!again.new_song(&was), "from its start");
        assert!(song("Outro", "Lumen", Some("/2")).new_song(&was));
        // Two songs of the same name: by another, or only another track.
        assert!(song("Intro", "Drive", Some("/1")).new_song(&was));
        assert!(song("Intro", "Lumen", Some("/2")).new_song(&was));
        // What comes a moment late, or goes, is no new song.
        assert!(!song("Intro", "Lumen", Some("/1")).new_song(&song("Intro", "", None)));
        assert!(!song("Intro", "", None).new_song(&was));
        assert!(!song("", "", None).new_song(&was), "no title yet");
        // Another player's song isn't the next one here.
        let mut other = song("Outro", "Lumen", None);
        other.player = "other".into();
        assert!(!other.new_song(&was));
    }

    #[test]
    fn a_player_between_two_songs_stays_as_it_was() {
        let song = |title: &str, art: Option<&str>, playing: bool| Read {
            title: title.into(),
            playing,
            art: art.map(str::to_owned),
            ..Read::default()
        };
        let was = song("a", Some("file:///a.png"), true);
        let hurry = Hurry {
            player: "p".into(),
            was: was.clone(),
            next: Instant::now(),
            until: Instant::now(),
        };
        // Stopped for a moment, or with no title: still the last song.
        for mut r in [song("b", None, false), song("", None, true)] {
            assert!(!hurry.look(&mut r, Some(&was)));
            assert_eq!((r.title.as_str(), r.playing), ("a", true));
        }
        // The same song still, then the new one with the old cover, or
        // none, then with its own.
        for (mut r, done) in [
            (song("a", Some("file:///a.png"), true), false),
            (song("b", Some("file:///a.png"), true), false),
            (song("b", None, true), false),
            (song("b", Some("file:///b.png"), true), true),
        ] {
            let title = r.title.clone();
            assert_eq!(hurry.look(&mut r, Some(&was)), done);
            assert_eq!(r.title, title, "a song is taken as it's read");
        }
    }

    #[test]
    fn the_shown_player_stays_while_it_plays() {
        let found = |s: &[(&str, Status)]| -> Vec<(String, Status)> {
            s.iter().map(|(n, st)| (n.to_string(), *st)).collect()
        };
        let f = found(&[
            ("a", Status::Paused),
            ("b", Status::Playing),
            ("c", Status::Playing),
        ]);
        assert_eq!(choose(&f, None, None), Some(1), "a playing one first");
        assert_eq!(
            choose(&f, Some("c"), None),
            Some(2),
            "the shown one keeps playing"
        );
        assert_eq!(
            choose(&f, Some("a"), None),
            Some(1),
            "playing beats the paused shown one"
        );
        let f = found(&[("a", Status::Paused), ("b", Status::Paused)]);
        assert_eq!(
            choose(&f, Some("b"), None),
            Some(1),
            "the shown one stays paused"
        );
        assert_eq!(choose(&f, None, None), Some(0));
        let f = found(&[("a", Status::Paused), ("b", Status::Playing)]);
        assert_eq!(
            choose(&f, Some("b"), Some("a")),
            Some(0),
            "the one picked stays, even paused"
        );
        let f = found(&[("a", Status::Stopped)]);
        assert_eq!(
            choose(&f, Some("a"), Some("a")),
            None,
            "stopped never shows"
        );
    }

    #[test]
    fn the_position_moves_on_only_while_playing() {
        let at = Instant::now();
        let mut p = Playing {
            position: Duration::from_secs(10),
            length: Some(Duration::from_secs(100)),
            ..Playing::example(at)
        };
        assert_eq!(
            p.position(at + Duration::from_secs(5)),
            Duration::from_secs(15)
        );
        assert_eq!(
            p.position(at + Duration::from_secs(500)),
            Duration::from_secs(100),
            "never past the end"
        );
        p.playing = false;
        assert_eq!(
            p.position(at + Duration::from_secs(5)),
            Duration::from_secs(10)
        );
        assert_eq!(clock_time(Duration::from_secs(65)), "1:05");
        assert_eq!(clock_time(Duration::from_secs(3725)), "1:02:05");
    }

    #[test]
    fn a_cover_is_cut_square_with_its_colour() {
        let img = image::RgbaImage::from_fn(40, 20, |x, _| {
            if x < 20 {
                image::Rgba([200, 60, 30, 255])
            } else {
                image::Rgba([210, 70, 40, 255])
            }
        });
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let Cover { pix, tone, .. } = cover(&png).unwrap();
        assert_eq!((pix.width(), pix.height()), (ART, ART));
        assert!(tone[0] > tone[1] && tone[1] >= tone[2], "{tone:?}");
        assert_eq!(
            art_bytes("http://example.invalid/a.png"),
            None,
            "https only"
        );
        // Too big to decode: never read.
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(ART_MOST + 1, 2))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(cover(&png).is_none());
        assert!(cover(b"not a picture").is_none());
    }

    #[test]
    fn a_player_s_answer_is_read_without_its_bulk() {
        // As a player answers GetAll: the track's details, with a byte list
        // in them and beside them that's never read.
        let mut meta: HashMap<&str, Value> = HashMap::new();
        meta.insert("xesam:title", Value::from("Night static"));
        meta.insert("mpris:artUrl", Value::from("file:///tmp/cover.png"));
        meta.insert("x:art-bytes", Value::from(vec![1u8; 64 << 10]));
        let mut all: HashMap<&str, Value> = HashMap::new();
        all.insert("PlaybackStatus", Value::from("Playing"));
        all.insert("CanGoNext", Value::from(true));
        all.insert("Metadata", Value::from(meta));
        all.insert("x:blob", Value::from(vec![2u8; 64 << 10]));
        let msg = zbus::Message::method_call("/a", "B")
            .unwrap()
            .build(&(all,))
            .unwrap();
        let Props(props) = msg.body().deserialize::<Props>().unwrap();
        assert!(!props.contains_key("x:blob"));
        let r = read(&props);
        assert!(r.playing && r.can_next);
        assert_eq!(r.title, "Night static");
        assert_eq!(r.art.as_deref(), Some("file:///tmp/cover.png"));
    }

    #[test]
    fn a_cover_is_read_from_its_file_or_a_link_to_it() {
        let dir = std::env::temp_dir().join(format!("sauron-art-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cover one.png");
        std::fs::write(&file, b"cover bytes").unwrap();
        let link = dir.join("link.png");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let url =
            |p: &std::path::Path| format!("file://{}", p.to_str().unwrap().replace(' ', "%20"));
        assert_eq!(art_bytes(&url(&file)).as_deref(), Some(&b"cover bytes"[..]));
        // Players' covers are often links (a Flatpak's, a cache's).
        assert_eq!(art_bytes(&url(&link)).as_deref(), Some(&b"cover bytes"[..]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_cover_named_as_a_fifo_is_never_waited_on() {
        let dir = std::env::temp_dir().join(format!("sauron-art-fifo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("cover.png");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let url = format!("file://{}", fifo.to_str().unwrap());
        // Read on a thread of its own: were it to wait, the test fails
        // instead of hanging.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(art_bytes(&url));
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("never waits"),
            None
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_latest_volume_and_seek_are_sent() {
        let s = |n| Command::Seek(Duration::from_secs(n));
        let batch = vec![
            Command::Volume(0.1),
            s(10),
            Command::Volume(0.2),
            Command::Next,
            Command::Volume(0.3),
            s(20),
        ];
        assert_eq!(
            coalesce(batch),
            vec![Command::Next, Command::Volume(0.3), s(20)],
            "a drag's many values are one, the last"
        );
        assert_eq!(coalesce(vec![Command::Toggle]), vec![Command::Toggle]);
        assert_eq!(
            coalesce(vec![Command::Toggle, Command::Toggle]),
            vec![Command::Toggle, Command::Toggle],
            "buttons all count"
        );
    }

    #[test]
    fn a_seek_goes_to_the_exact_point() {
        assert_eq!(
            track_path(Some("/org/mpris/track/7")).map(|p| p.to_string()),
            Some("/org/mpris/track/7".into())
        );
        assert_eq!(
            track_path(Some(NO_TRACK)),
            None,
            "no track: a relative seek"
        );
        assert_eq!(track_path(Some("spotify:track:4uLU6hMC")), None);
        assert_eq!(track_path(None), None);
        let s = Duration::from_secs;
        assert_eq!(seek_by(s(100), s(72)), 28_000_000);
        assert_eq!(seek_by(s(10), s(72)), -62_000_000, "back");
    }

    #[test]
    fn long_track_text_is_cut() {
        let mut meta = HashMap::new();
        meta.insert("xesam:title", Value::from("t".repeat(10_000)));
        meta.insert(
            "xesam:artist",
            Value::from(vec!["é".repeat(5000), "b".repeat(5000)]),
        );
        let r = read(&props("Playing", meta));
        assert_eq!(r.title.chars().count(), TEXT_MOST);
        assert_eq!(r.artist.chars().count(), TEXT_MOST);
        assert!(r.artist.starts_with('é'));
    }
}
