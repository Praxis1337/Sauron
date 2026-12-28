//! The x11vnc log itself: which file is read, and whose words count.

use super::*;

const CONNECTED: &str = "17/12/2026 09:05:00 Got connection from client 192.0.2.42\n";

#[test]
fn unit_refuses_a_log_that_is_a_link_or_a_pipe() {
    use std::io::Write;
    let mut m = Machine::new("log_kinds");
    let log = m.tmp.path.join("log");

    // Through a link: nothing it leads to is read, however it grows.
    let behind = m.tmp.path.join("behind");
    fs::write(&behind, "").unwrap();
    std::os::unix::fs::symlink(&behind, &log).unwrap();
    assert!(m.peers(0).is_empty());
    fs::write(&behind, CONNECTED).unwrap();
    assert!(m.peers(1).is_empty());
    assert!(m.watch.vnc_events.is_empty());

    // A pipe nobody writes to would hold up whoever opens it plainly.
    fs::remove_file(&log).unwrap();
    let path = std::ffi::CString::new(log.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    assert!(m.peers(2).is_empty());
    // And one with something to say isn't listened to.
    let mut pipe = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&log)
        .unwrap();
    pipe.write_all(CONNECTED.as_bytes()).unwrap();
    assert!(m.peers(3).is_empty());
    assert!(m.watch.vnc_events.is_empty());

    // The same words in a plain file are.
    fs::remove_file(&log).unwrap();
    m.log(CONNECTED);
    assert_eq!(m.poll(4), [("VNC", 5900)]);
    assert_eq!(m.watch.vnc_events, [CONNECTED.trim_end()]);
}

/// The loose reader finds a viewer wherever the line has one; the strict one
/// takes only the server's own plain line.
#[test]
fn unit_only_a_plain_line_says_a_viewer_left() {
    let ip: IpAddr = [10, 23, 1, 3].into();
    for plain in [
        "17/12/2026 09:05:00 Client 10.23.1.3 gone",
        "17/12/2026 09:05:00 Client ::ffff:10.23.1.3 gone",
        "Client 10.23.1.3 gone",
    ] {
        assert_eq!(viewer_left(plain), Some(ip), "{plain}");
        assert_eq!(log_viewer(plain), Some(ip), "{plain}");
    }
    for more in [
        "17/12/2026 09:05:00 x: Client 10.23.1.3 gone",
        "17/12/2026 09:05:00 Client 10.23.1.3 gone wrong",
        "17/12/2026 09:05:00 Client [10.23.1.3] gone",
        "17/12/2026 09:05:00 Client 10.23.1.3 gone\n",
    ] {
        assert_eq!(viewer_left(more), None, "{more}");
        assert_eq!(log_viewer(more), Some(ip), "{more}");
    }
    assert_eq!(viewer_left("17/12/2026 09:05:00 Client gone"), None);
}
