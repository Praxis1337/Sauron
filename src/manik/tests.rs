use super::*;

fn dir(label: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bc-manik-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn sample(d: &Path, key: &[u8; 32]) {
    let mut w = Writer::open(d, key).unwrap();
    w.write("screenshot", "xwd took a picture (pid 1, uid 2)")
        .unwrap();
    w.write("remote_login", "bocal signed in from 10.23.1.3")
        .unwrap();
    let mut w = Writer::open(d, key).unwrap(); // a second run continues
    w.write("camera", "cheese is using your camera").unwrap();
}

fn file_lines(d: &Path) -> Vec<String> {
    fs::read_to_string(d.join(FILE))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn save(d: &Path, lines: &[String]) {
    fs::write(
        d.join(FILE),
        lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();
}

#[test]
fn entries_read_back_and_are_unreadable_on_disk() {
    let d = dir("roundtrip");
    let key = [7u8; 32];
    sample(&d, &key);
    let report = read(&d, &key);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let kinds: Vec<&str> = report.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["screenshot", "remote_login", "camera"]);
    assert_eq!(report.entries[1].detail, "bocal signed in from 10.23.1.3");
    let raw = fs::read_to_string(d.join(FILE)).unwrap();
    assert!(!raw.contains("bocal") && !raw.contains("xwd"));
    // Another key reads nothing and says so.
    let other = read(&d, &[8u8; 32]);
    assert!(other.entries.is_empty() && !other.problems.is_empty());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn removed_changed_or_cut_entries_show() {
    let key = [9u8; 32];
    // A line removed from the middle.
    let d = dir("removed");
    sample(&d, &key);
    let mut lines = file_lines(&d);
    lines.remove(2);
    save(&d, &lines);
    let r = read(&d, &key);
    assert!(
        r.problems.iter().any(|p| p.contains("were removed")),
        "{:?}",
        r.problems
    );
    // A changed entry.
    sample(&d, &key);
    let d = dir("changed");
    sample(&d, &key);
    let mut lines = file_lines(&d);
    let mut parts: Vec<String> = lines[1].split(' ').map(str::to_owned).collect();
    let flipped = if &parts[3][0..2] == "00" { "01" } else { "00" };
    parts[3].replace_range(0..2, flipped);
    lines[1] = parts.join(" ");
    save(&d, &lines);
    let r = read(&d, &key);
    assert!(
        r.problems.iter().any(|p| p.contains("changed")),
        "{:?}",
        r.problems
    );
    // The end cut off.
    let d = dir("cut");
    sample(&d, &key);
    let mut lines = file_lines(&d);
    lines.pop();
    save(&d, &lines);
    let r = read(&d, &key);
    assert!(
        r.problems.iter().any(|p| p.contains("cut off")),
        "{:?}",
        r.problems
    );
    // A forged line added.
    let d = dir("added");
    sample(&d, &key);
    let mut lines = file_lines(&d);
    lines.insert(1, "E 1 00 00 00".into());
    save(&d, &lines);
    assert!(!read(&d, &key).problems.is_empty());
    for label in ["removed", "changed", "cut", "added"] {
        fs::remove_dir_all(dir(label)).unwrap();
    }
}

#[test]
fn the_text_version_has_every_entry_in_full() {
    let d = dir("text");
    let key = [4u8; 32];
    let mut w = Writer::open(&d, &key).unwrap();
    let long = "a long detail line ".repeat(200);
    w.write("remote_login", &format!("first line\n{long}"))
        .unwrap();
    w.write("camera", "cheese (pid 9)").unwrap();
    let text = render_text(&read(&d, &key));
    assert!(text.contains("No entries were removed or changed."));
    assert!(text.contains("remote_login") && text.contains("    first line"));
    assert!(text.contains(long.trim_end()), "nothing is shortened");
    assert!(text.find("remote_login").unwrap() < text.find("camera").unwrap());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn clearing_starts_a_clean_log_that_reads_intact() {
    let d = dir("clear");
    let key = [2u8; 32];
    sample(&d, &key);
    let mut w = Writer::open(&d, &key).unwrap();
    w.write("before", "to be cleared").unwrap();
    w.clear().unwrap();
    w.write("log_cleared", "You cleared the detailed log.")
        .unwrap();
    let r = read(&d, &key);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    let kinds: Vec<&str> = r.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["log_cleared"]);
    assert_eq!(r.starts_at, 0);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn logs_under_the_earlier_names_carry_on() {
    let d = dir("legacy");
    let key = [6u8; 32];
    let mut w = Writer::open(&d, &key).unwrap();
    w.write("test", "before the rename").unwrap();
    drop(w);
    for (old, new) in LEGACY {
        if d.join(new).exists() {
            fs::rename(d.join(new), d.join(old)).unwrap();
        }
    }
    let mut w = Writer::open(&d, &key).unwrap();
    w.write("test", "after the rename").unwrap();
    assert!(!d.join("manik.txt").exists() && d.join(FILE).exists());
    let r = read(&d, &key);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.entries.len(), 2);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_full_log_rotates_and_the_chain_continues() {
    let d = dir("rotate");
    let key = [3u8; 32];
    let mut w = Writer::open(&d, &key).unwrap();
    let big = "x".repeat(MAX_ENTRY);
    while !d.join(OLD).exists() {
        w.write("filler", &big).unwrap();
    }
    w.write("after", "rotation").unwrap();
    let r = read(&d, &key);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.entries.last().unwrap().detail, "rotation");
    // A long entry is cut to the limit, not refused.
    assert!(r.entries[0].detail.len() < MAX_ENTRY);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_run_longer_than_two_files_stays_readable() {
    let d = dir("rotate-twice");
    let key = [5u8; 32];
    let mut w = Writer::open(&d, &key).unwrap();
    let big = "y".repeat(MAX_ENTRY);
    while !d.join(OLD).exists() {
        w.write("filler", &big).unwrap();
    }
    let first = fs::read_to_string(d.join(OLD)).unwrap();
    let first = first.lines().next().unwrap().to_owned();
    while fs::read_to_string(d.join(OLD)).unwrap().lines().next() == Some(first.as_str()) {
        w.write("filler", &big).unwrap();
    }
    w.write("after", "two rotations").unwrap();
    let r = read(&d, &key);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert!(r.entries.len() > 100, "every kept entry can be read");
    assert_eq!(r.entries.last().unwrap().detail, "two rotations");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn lines_cut_off_while_stopped_still_show_after_a_restart() {
    let d = dir("cut-restart");
    let key = [6u8; 32];
    sample(&d, &key);
    let mut lines = file_lines(&d);
    lines.pop();
    save(&d, &lines);
    let mut w = Writer::open(&d, &key).unwrap();
    w.write("later", "after the restart").unwrap();
    let r = read(&d, &key);
    assert!(
        r.problems.iter().any(|p| p.contains("were removed")),
        "{:?}",
        r.problems
    );
    assert_eq!(r.entries.last().unwrap().detail, "after the restart");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn lines_removed_from_the_start_show_but_rotation_does_not() {
    let key = [8u8; 32];
    // Rotated twice: what's gone was cleared to save space.
    let d = dir("start-rotated");
    let mut w = Writer::open(&d, &key).unwrap();
    let big = "z".repeat(MAX_ENTRY);
    while !d.join(OLD).exists() {
        w.write("filler", &big).unwrap();
    }
    w.write("after", "rotation").unwrap();
    drop(w);
    let r = read(&d, &key);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    // The older file deleted while BeauCold is stopped: that shows.
    fs::remove_file(d.join(OLD)).unwrap();
    let r = read(&d, &key);
    assert!(
        r.problems.iter().any(|p| p.contains("start of the log")),
        "{:?}",
        r.problems
    );
    // ...and still shows after BeauCold starts again.
    Writer::open(&d, &key).unwrap().write("later", "x").unwrap();
    let r = read(&d, &key);
    assert!(
        r.problems.iter().any(|p| p.contains("start of the log")),
        "{:?}",
        r.problems
    );
    // Every file deleted, the note kept: the next start shows the gap.
    let d = dir("all-gone");
    sample(&d, &key);
    fs::remove_file(d.join(FILE)).unwrap();
    Writer::open(&d, &key).unwrap().write("later", "x").unwrap();
    assert!(!read(&d, &key).problems.is_empty());
    for label in ["start-rotated", "all-gone"] {
        fs::remove_dir_all(dir(label)).unwrap();
    }
}

#[test]
fn after_a_failed_write_the_next_entry_uses_new_keys() {
    let d = dir("broken");
    let key = [2u8; 32];
    let mut w = Writer::open(&d, &key).unwrap();
    w.write("one", "first").unwrap();
    let enc = *w.enc;
    w.broken = true;
    w.write("two", "second").unwrap();
    assert_ne!(*w.enc, enc, "a fresh run, never the same keystream");
    let r = read(&d, &key);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.entries.len(), 2);
    fs::remove_dir_all(d).unwrap();
}
