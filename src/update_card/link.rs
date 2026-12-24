//! What Sauron and its update card say to each other: Sauron writes the
//! release and the install's steps on the card's stdin, the card prints what
//! the person chose on its stdout, one line each.
use crate::popup::{escape, unescape};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{ChildStdin, Command as Process, Stdio},
    sync::{Arc, Mutex},
};

/// The longest line, and the largest banner, the card reads.
const MAX_LINE: u64 = 64 * 1024;
const MAX_BANNER: usize = 8 * 1024 * 1024;

/// The release the card offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    pub notes: Vec<String>,
    /// The verified banner, as published (PNG, JPEG or WebP).
    pub banner: Option<Vec<u8>>,
    /// Why it didn't install, when it was tried behind a hidden card.
    pub failed: Option<String>,
}

/// From Sauron to the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Say {
    /// A release to offer; a later one takes its place.
    Offer(Offer),
    /// The install reached this stage (`sauron::updates::DOWNLOADING`…).
    Stage(u8),
    /// This many bytes are here, of so many when known (else 0).
    Got(u64, u64),
    /// The install failed, and why.
    Failed(String),
    /// Close: something more urgent needs the screen.
    Close,
}

/// From the card to Sauron.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    Update,
    Later,
    /// Hide pressed while it installs: the install goes on.
    Hide,
    /// The card is gone; the error when it could never show.
    Closed(Result<(), String>),
}

/// Writes to the open card; empty when none is open.
#[derive(Clone, Default)]
pub struct Link(Arc<Mutex<Option<ChildStdin>>>);

impl Link {
    fn held(&self) -> std::sync::MutexGuard<'_, Option<ChildStdin>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Tell the card, if one is open.
    pub fn say(&self, say: &Say) {
        if let Some(stdin) = self.held().as_mut() {
            // A card that just closed: its end is heard on its own.
            let _ = write_say(stdin, say);
        }
    }
}

fn write_say(out: &mut impl Write, say: &Say) -> std::io::Result<()> {
    match say {
        Say::Offer(offer) => {
            writeln!(out, "release\t{}", escape(&offer.version))?;
            for note in &offer.notes {
                writeln!(out, "note\t{}", escape(note))?;
            }
            if let Some(banner) = offer.banner.as_ref().filter(|b| b.len() <= MAX_BANNER) {
                writeln!(out, "banner\t{}", banner.len())?;
                out.write_all(banner)?;
            }
            if let Some(why) = &offer.failed {
                writeln!(out, "why\t{}", escape(why))?;
            }
            writeln!(out, "offer")?;
        }
        Say::Stage(stage) => writeln!(out, "stage\t{stage}")?,
        Say::Got(here, all) => writeln!(out, "got\t{here}\t{all}")?,
        Say::Failed(why) => writeln!(out, "failed\t{}", escape(why))?,
        Say::Close => writeln!(out, "close")?,
    }
    out.flush()
}

/// The next thing Sauron says; `None` once it's gone (or makes no sense).
pub fn read_say(input: &mut impl BufRead) -> Option<Say> {
    let mut offer = Offer::default();
    loop {
        let mut line = String::new();
        let read = input.by_ref().take(MAX_LINE).read_line(&mut line).ok()?;
        if read == 0 || !line.ends_with('\n') {
            return None;
        }
        let (word, rest) = line
            .trim_end_matches('\n')
            .split_once('\t')
            .unwrap_or((line.trim_end_matches('\n'), ""));
        match word {
            "release" => {
                offer = Offer {
                    version: unescape(rest),
                    ..Offer::default()
                }
            }
            "note" => offer.notes.push(unescape(rest)),
            "banner" => {
                let size = rest.parse().ok().filter(|&n| n <= MAX_BANNER)?;
                let mut bytes = vec![0; size];
                input.read_exact(&mut bytes).ok()?;
                offer.banner = Some(bytes);
            }
            "why" => offer.failed = Some(unescape(rest)),
            "offer" => return Some(Say::Offer(offer)),
            "stage" => return Some(Say::Stage(rest.parse().ok()?)),
            "got" => {
                let (here, all) = rest.split_once('\t')?;
                return Some(Say::Got(here.parse().ok()?, all.parse().ok()?));
            }
            "failed" => return Some(Say::Failed(unescape(rest))),
            "close" => return Some(Say::Close),
            _ => {}
        }
    }
}

/// Open the card (`program --update-card dark|light`) with `offer`, and pass
/// what it says to `heard` until it's gone. Runs for as long as the card is
/// open. The card outlives this copy of Sauron: it stays up while an update
/// restarts it.
pub fn show(
    program: &Path,
    dark: bool,
    calm: bool,
    offer: &Offer,
    link: &Link,
    mut heard: impl FnMut(Heard),
) {
    let opened = Process::new(program)
        .args(["--update-card", if dark { "dark" } else { "light" }])
        .env_remove("SAURON_LOGIN")
        .env_remove("SCREENGUARD_LOGIN")
        .env("SAURON_ACCENT", crate::theme::accent().as_ini_str())
        .env("SAURON_REDUCE_MOTION", if calm { "1" } else { "0" })
        .env("ICED_BACKEND", crate::glass_card::BACKEND)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn();
    let mut child = match opened {
        Ok(child) => child,
        Err(e) => {
            return heard(Heard::Closed(Err(format!(
                "Could not open the update card: {e}"
            ))))
        }
    };
    // Its glass reads the screen: not a screenshot to alert about.
    let _own = sauron::screenshots::own_card(&child);
    if let Some(mut stdin) = child.stdin.take() {
        let _ = write_say(&mut stdin, &Say::Offer(offer.clone()));
        *link.held() = Some(stdin);
    }
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout.take(MAX_LINE)).lines() {
            match line.as_deref() {
                Ok("update") => heard(Heard::Update),
                Ok("later") => heard(Heard::Later),
                Ok("hide") => heard(Heard::Hide),
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    let status = child.wait();
    link.held().take();
    heard(Heard::Closed(match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("The update card failed ({s}).")),
        Err(e) => Err(e.to_string()),
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_said_arrives_as_it_was() {
        let offer = Offer {
            version: "0.8.0-beta".into(),
            notes: vec!["Notes: a\ttab\\".into(), "two\nlines".into()],
            // Bytes that look like lines of their own.
            banner: Some(b"\noffer\nclose\n\0\xff".to_vec()),
            failed: Some("No\tnetwork".into()),
        };
        let said = [
            Say::Offer(offer),
            Say::Stage(2),
            Say::Got(7_600_000, 16_200_000),
            Say::Failed("No network.\nTry later".into()),
            Say::Offer(Offer {
                version: "0.8.1".into(),
                ..Offer::default()
            }),
            Say::Close,
        ];
        let mut wire = Vec::new();
        for say in &said {
            write_say(&mut wire, say).unwrap();
        }
        let mut input = &wire[..];
        for say in said {
            assert_eq!(read_say(&mut input), Some(say));
        }
        assert_eq!(read_say(&mut input), None);
    }

    #[test]
    fn a_broken_or_huge_message_ends_the_talk() {
        assert_eq!(read_say(&mut &b"stage\t2"[..]), None);
        assert_eq!(read_say(&mut &b"banner\t99999999999\n"[..]), None);
        assert_eq!(read_say(&mut &b"banner\t10\nshort"[..]), None);
    }

    #[test]
    fn what_the_card_prints_is_heard_until_it_closes() {
        let dir = std::env::temp_dir().join(format!("sauron-card-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |name: &str, script: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
                .unwrap();
            let offer = Offer {
                version: "9".into(),
                ..Offer::default()
            };
            for _ in 0..100 {
                let mut all = Vec::new();
                show(&path, true, false, &offer, &Link::default(), |h| {
                    all.push(h)
                });
                // Another test's fork can hold the new file open a moment.
                match &all[..] {
                    [Heard::Closed(Err(e))] if e.contains("busy") => {
                        std::thread::sleep(std::time::Duration::from_millis(10))
                    }
                    _ => return all,
                }
            }
            panic!("still busy");
        };
        assert_eq!(
            run(
                "good",
                "[ \"$1 $2\" = '--update-card dark' ] || exit 3\nread -r a\nread -r b\n[ \"$b\" = offer ] && echo update\necho hide\necho later"
            ),
            [
                Heard::Update,
                Heard::Hide,
                Heard::Later,
                Heard::Closed(Ok(()))
            ]
        );
        assert!(matches!(&run("bad", "exit 1")[..], [Heard::Closed(Err(_))]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
