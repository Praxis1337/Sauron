use super::crypto::{
    ctr, derive, fingerprint, hex, last_line, private_append, random32, read_private, tag, tag_ok,
    unhex32,
};
use super::{rename_legacy, Key, FILE, HEAD, LEGACY, MAX_ENTRY, OLD, ROTATE_AT};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

/// Writes entries for one run of BeauCold.
pub struct Writer {
    dir: PathBuf,
    /// The log key, to start again after the log is cleared.
    key: Key,
    head_key: Key,
    pub(super) enc: Key,
    mac: Key,
    /// The next line's number, and the fingerprint of the line before it.
    pub(super) seq: u64,
    prev: [u8; 32],
    /// The first entry that should still be in the log (older ones were
    /// rotated out), and the first one in the current file.
    start: u64,
    file_start: u64,
    /// A write failed part way: its line number may already be on disk, so
    /// the next entry starts a new run (fresh keys) before anything else,
    /// never reusing a keystream.
    pub(super) broken: bool,
}

/// The note of the log's end, `index.state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Head {
    /// The last line written, and its fingerprint.
    pub(super) seq: u64,
    pub(super) fp: [u8; 32],
    /// The first entry that should still be there (`None` in notes written
    /// before this was kept).
    pub(super) start: Option<u64>,
}

/// `index.state`: `Some(Ok)` if its tag is right, `Some(Err)` if it's
/// there but changed, `None` if missing.
pub(super) fn read_head(dir: &Path, head_key: &[u8; 32]) -> Option<Result<Head, ()>> {
    let text = match read_private(&dir.join(HEAD)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => return Some(Err(())),
    };
    let parts: Vec<&str> = text.split_whitespace().collect();
    let parsed = (|| {
        if parts.first() == Some(&"2") {
            let seq: u64 = parts.get(1)?.parse().ok()?;
            let fp = unhex32(parts.get(2)?)?;
            let start: u64 = parts.get(3)?.parse().ok()?;
            let t = unhex32(parts.get(4)?)?;
            let ok = tag_ok(
                head_key,
                &[b"2", &seq.to_be_bytes(), &fp, &start.to_be_bytes()],
                &t,
            );
            ok.then_some(Head {
                seq,
                fp,
                start: Some(start),
            })
        } else {
            let seq: u64 = parts.first()?.parse().ok()?;
            let fp = unhex32(parts.get(1)?)?;
            let t = unhex32(parts.get(2)?)?;
            tag_ok(head_key, &[&seq.to_be_bytes(), &fp], &t).then_some(Head {
                seq,
                fp,
                start: None,
            })
        }
    })();
    Some(parsed.ok_or(()))
}

/// The number of the first line of `text`.
pub(super) fn first_seq(text: &str) -> Option<u64> {
    text.lines()
        .find(|l| !l.is_empty())?
        .split(' ')
        .nth(1)?
        .parse()
        .ok()
}

impl Writer {
    /// Continue the log in `dir` (a private folder) with `key`, starting a
    /// new run.
    pub fn open(dir: &Path, key: &[u8; 32]) -> io::Result<Self> {
        rename_legacy(dir);
        let current = read_private(&dir.join(FILE)).unwrap_or_default();
        let old = read_private(&dir.join(OLD)).unwrap_or_default();
        let (mut seq, mut prev) = last_line(&current)
            .or_else(|| last_line(&old))
            .map_or((0, [0; 32]), |(seq, fp)| (seq + 1, fp));
        let head_key = derive(key, b"", "beaucold manik head v1");
        let head = read_head(dir, &head_key).and_then(Result::ok);
        // Lines cut off the end while BeauCold was stopped: carry on after
        // the last line written, so the gap shows instead of being covered
        // over by a new note of the end.
        if let Some(head) = head {
            if head.seq + 1 > seq {
                seq = head.seq + 1;
                prev = head.fp;
            }
        }
        // Where the log should begin: as noted, so lines removed from the
        // start while BeauCold was stopped keep showing too.
        let found = first_seq(&old).or_else(|| first_seq(&current));
        let start = head.and_then(|h| h.start).or(found).unwrap_or(seq).min(seq);
        let file_start = first_seq(&current).unwrap_or(seq);
        let mut writer = Self {
            dir: dir.to_owned(),
            key: Zeroizing::new(*key),
            head_key,
            enc: Zeroizing::new([0; 32]),
            mac: Zeroizing::new([0; 32]),
            seq,
            prev,
            start,
            file_start,
            broken: false,
        };
        writer.start_run()?;
        Ok(writer)
    }

    /// Begin a run: a header line with a fresh salt, and that run's keys.
    fn start_run(&mut self) -> io::Result<()> {
        let salt = random32()?;
        self.enc = derive(&self.key, &salt, "beaucold manik encrypt v1");
        self.mac = derive(&self.key, &salt, "beaucold manik tag v1");
        let header_key = derive(&self.key, b"", "beaucold manik run v1");
        let seq_bytes = self.seq.to_be_bytes();
        let t = tag(&header_key, &[b"S", &seq_bytes, &self.prev, &salt]);
        let line = format!(
            "S {} {} {} {}",
            self.seq,
            hex(&self.prev),
            hex(&salt),
            hex(&t)
        );
        self.append(line)
    }

    fn append(&mut self, line: String) -> io::Result<()> {
        let written = self.append_line(line);
        if written.is_err() {
            self.broken = true;
        }
        written
    }

    fn append_line(&mut self, line: String) -> io::Result<()> {
        let path = self.dir.join(FILE);
        let mut file = private_append(&path)?;
        file.write_all(format!("{line}\n").as_bytes())?;
        file.sync_data()?;
        // The line is there: its number is used, whatever happens next.
        let fp = fingerprint(&line);
        let written = self.seq;
        self.seq += 1;
        self.prev = fp;
        // The last line's number and fingerprint, and the first that should
        // still be there, tagged: for spotting lines cut off either end.
        let start = self.start;
        let t = tag(
            &self.head_key,
            &[b"2", &written.to_be_bytes(), &fp, &start.to_be_bytes()],
        );
        let temporary = self.dir.join(format!(".{HEAD}.{}", std::process::id()));
        let _ = fs::remove_file(&temporary);
        let mut head = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)?;
        head.write_all(format!("2 {written} {} {start} {}\n", hex(&fp), hex(&t)).as_bytes())?;
        head.sync_data()?;
        fs::rename(&temporary, self.dir.join(HEAD))?;
        Ok(())
    }

    /// Delete every entry, then start the log again from #0, so it reads as
    /// a new log rather than a damaged one.
    pub fn clear(&mut self) -> io::Result<()> {
        for entry in fs::read_dir(&self.dir)?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let ours = [FILE, OLD, HEAD].contains(&name.as_ref())
                || LEGACY.iter().any(|(old, _)| *old == name)
                || name.starts_with("index.unreadable-")
                || name.starts_with("manik.unreadable-");
            if ours {
                fs::remove_file(entry.path())?;
            }
        }
        let key = Zeroizing::new(*self.key);
        *self = Self::open(&self.dir.clone(), &key)?;
        Ok(())
    }

    /// Add one entry: what happened (`kind`) and all its details, now.
    pub fn write(&mut self, kind: &str, detail: &str) -> io::Result<()> {
        self.write_at(kind, detail, chrono::Local::now())
    }

    /// Add one entry that happened at `when` (kept while the log was locked).
    pub fn write_at(
        &mut self,
        kind: &str,
        detail: &str,
        when: chrono::DateTime<chrono::Local>,
    ) -> io::Result<()> {
        if self.broken {
            self.broken = false;
            self.start_run()?;
        }
        // A full file moves aside, and the new one starts with its own run
        // header, so each file can be read without the one before it.
        let path = self.dir.join(FILE);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.len() > ROTATE_AT) {
            fs::rename(&path, self.dir.join(OLD))?;
            // The file before is gone now: the log begins where the one
            // just moved aside does.
            self.start = self.file_start;
            self.file_start = self.seq;
            self.start_run()?;
        }
        let time = when.format("%Y-%m-%d %H:%M:%S%.3f %z");
        let mut text = format!("{time}\t{kind}\t{detail}");
        if text.len() > MAX_ENTRY {
            let mut end = MAX_ENTRY;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        let mut data = text.into_bytes();
        ctr(&self.enc, self.seq, &mut data);
        let seq = self.seq.to_be_bytes();
        let t = tag(&self.mac, &[b"E", &seq, &self.prev, &data]);
        let line = format!(
            "E {} {} {} {}",
            self.seq,
            hex(&self.prev),
            hex(&data),
            hex(&t)
        );
        data.iter_mut().for_each(|b| *b = 0);
        self.append(line)
    }
}
