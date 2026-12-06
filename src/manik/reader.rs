use super::crypto::{ctr, derive, fingerprint, read_private, tag_ok, unhex, unhex32};
use super::writer::read_head;
use super::{rename_legacy, Key, FILE, OLD};
use std::{io, path::Path};

/// One entry, decrypted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub seq: u64,
    pub time: String,
    pub kind: String,
    pub detail: String,
}

/// The whole log, read back and checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub entries: Vec<Entry>,
    /// Signs of tampering or damage, in words. Empty: the log is intact.
    pub problems: Vec<String>,
    /// Entries before this number were rotated out (normal, not tampering).
    pub starts_at: u64,
}

/// Read and check the log in `dir` with `key`.
pub fn read(dir: &Path, key: &[u8; 32]) -> Report {
    rename_legacy(dir);
    let mut report = Report::default();
    let mut lines: Vec<String> = Vec::new();
    for name in [OLD, FILE] {
        match read_private(&dir.join(name)) {
            Ok(text) => lines.extend(text.lines().filter(|l| !l.is_empty()).map(str::to_owned)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => report.problems.push(format!("{name} can't be read: {e}")),
        }
    }
    let header_key = derive(key, b"", "sauron manik run v1");
    let head_key = derive(key, b"", "sauron manik head v1");
    let mut run: Option<(Key, Key)> = None;
    let mut expected: Option<(u64, [u8; 32])> = None;
    let mut first: Option<u64> = None;
    for (index, line) in lines.iter().enumerate() {
        let parts: Vec<&str> = line.split(' ').collect();
        let parsed = (|| {
            let seq: u64 = parts.get(1)?.parse().ok()?;
            let prev = unhex32(parts.get(2)?)?;
            Some((seq, prev))
        })();
        let Some((seq, prev)) = parsed else {
            report.problems.push(format!(
                "Line {} isn't a log entry: something was added or damaged there.",
                index + 1
            ));
            expected = None;
            continue;
        };
        match expected {
            None if index == 0 => {
                report.starts_at = seq;
                first = Some(seq);
                if seq != 0 && prev == [0; 32] {
                    report.problems.push(format!(
                        "Entry #{seq} claims to be the first, but isn't #0."
                    ));
                }
            }
            Some((want_seq, want_prev)) if seq != want_seq || prev != want_prev => {
                report.problems.push(if seq > want_seq {
                    format!("Entries #{want_seq} to #{} were removed.", seq - 1)
                } else {
                    format!("The log was reordered or rewritten at entry #{seq}.")
                });
            }
            _ => (),
        }
        expected = Some((seq + 1, fingerprint(line)));
        let seq_bytes = seq.to_be_bytes();
        match (parts[0], parts.len()) {
            ("S", 5) => {
                let (Some(salt), Some(t)) = (unhex(parts[3]), unhex32(parts[4])) else {
                    report.problems.push(format!("Entry #{seq} is damaged."));
                    run = None;
                    continue;
                };
                if !tag_ok(&header_key, &[b"S", &seq_bytes, &prev, &salt], &t) {
                    report.problems.push(format!(
                        "Entry #{seq} (a start of Sauron) was changed or forged."
                    ));
                    run = None;
                    continue;
                }
                run = Some((
                    derive(key, &salt, "sauron manik encrypt v1"),
                    derive(key, &salt, "sauron manik tag v1"),
                ));
            }
            ("E", 5) => {
                let (Some(mut data), Some(t)) = (unhex(parts[3]), unhex32(parts[4])) else {
                    report.problems.push(format!("Entry #{seq} is damaged."));
                    continue;
                };
                let Some((enc, mac)) = &run else {
                    report.problems.push(format!(
                        "Entry #{seq} can't be checked: its start was removed or changed."
                    ));
                    continue;
                };
                if !tag_ok(mac, &[b"E", &seq_bytes, &prev, &data], &t) {
                    report
                        .problems
                        .push(format!("Entry #{seq} was changed or forged."));
                    continue;
                }
                ctr(enc, seq, &mut data);
                let text = String::from_utf8_lossy(&data).into_owned();
                // `zeroize` can't be optimized away like a plain loop can.
                zeroize::Zeroize::zeroize(&mut data);
                let mut fields = text.splitn(3, '\t');
                report.entries.push(Entry {
                    seq,
                    time: fields.next().unwrap_or_default().to_owned(),
                    kind: fields.next().unwrap_or_default().to_owned(),
                    detail: fields.next().unwrap_or_default().to_owned(),
                });
            }
            _ => report.problems.push(format!("Entry #{seq} is damaged.")),
        }
    }
    // The ends: compare with the tagged note of the last line written and
    // the first that should still be there.
    match read_head(dir, &head_key) {
        Some(Ok(head)) => {
            match expected {
                None => report.problems.push(format!(
                    "The log is empty, but {} entries were written.",
                    head.seq + 1
                )),
                Some((next, last_fp)) => {
                    if head.seq + 1 > next {
                        report.problems.push(format!(
                            "The end of the log was cut off: entries #{next} to #{} are missing.",
                            head.seq
                        ));
                    } else if head.seq + 1 == next && head.fp != last_fp {
                        report
                            .problems
                            .push(format!("The last entry (#{}) was replaced.", head.seq));
                    }
                }
            }
            if let (Some(start), Some(first)) = (head.start, first) {
                if first > start {
                    report.problems.push(format!(
                        "The start of the log was removed: entries #{start} to #{} are missing.",
                        first - 1
                    ));
                }
            }
        }
        Some(Err(())) => report
            .problems
            .push("The note of the last entry was changed or forged.".into()),
        None if lines.is_empty() => (),
        None => report.problems.push(
            "The note of the last entry is missing: the end of the log may have been cut off."
                .into(),
        ),
    }
    report
}

/// The whole log as plain text, oldest entry first, with every detail, for
/// reading in a text editor.
pub fn render_text(report: &Report) -> String {
    let mut out = String::from("Sauron detailed log\n");
    out.push_str(&format!(
        "Opened {}. {} entries.\n\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S %z"),
        report.entries.len()
    ));
    if report.problems.is_empty() {
        out.push_str("No entries were removed or changed.\n");
    } else {
        out.push_str("WARNING: this log was changed:\n");
        for problem in &report.problems {
            out.push_str(&format!("  - {problem}\n"));
        }
    }
    if report.starts_at > 0 {
        out.push_str(&format!(
            "Older entries (before #{}) were cleared to save space.\n",
            report.starts_at
        ));
    }
    for e in &report.entries {
        out.push_str(&format!("\n#{}  {}  {}\n", e.seq, e.time, e.kind));
        for line in e.detail.lines() {
            out.push_str(&format!("    {line}\n"));
        }
    }
    out
}
