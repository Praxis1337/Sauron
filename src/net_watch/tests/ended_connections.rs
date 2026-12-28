//! Connections that end between two polls, told by the kernel.

use super::*;

#[test]
fn unit_reports_a_viewer_that_came_and_went_between_two_polls() {
    let mut m = Machine::new("vnc_brief");
    m.rows(&[listening(ANY, 5900, 0, 31)]);
    assert!(m.peers(0).is_empty());
    // Never in the tables: only the kernel's word that it ended.
    m.ends([192, 0, 2, 42], 5900);
    let found = m.peers(1);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (
            found[0].protocol,
            found[0].state,
            found[0].local,
            found[0].remote
        ),
        ("VNC", "ENDED", 5900, 0xC738)
    );
    assert_eq!(found[0].owner.clone().unwrap().account, "root");
    assert!(found[0].detail().contains("state=ENDED"));
    // It was never open as far as the tables go: nothing closes later.
    assert!(m.peers(2).is_empty());
    assert!(m.watch.closed.is_empty());

    // Told twice in one go, reported once.
    m.ends([192, 0, 2, 43], 5900);
    m.ends([192, 0, 2, 43], 5900);
    assert_eq!(m.peers(3).len(), 1);

    // One the tables showed is reported from them, and its end is no news:
    // while it shows, in the poll it leaves, and well after.
    let open = [listening(ANY, 5900, 0, 31), viewer(5900)];
    m.rows(&open);
    assert_eq!(m.poll(4), [("VNC", 5900)]);
    m.ends([192, 0, 2, 42], 5900);
    assert!(m.peers(5).is_empty());
    m.rows(&open[..1]);
    m.ends([192, 0, 2, 42], 5900);
    assert!(m.peers(6).is_empty());
    assert_eq!(m.watch.closed.len(), 1);
    m.rows(&open);
    assert_eq!(m.poll(7), [("VNC", 5900)]);
    m.rows(&open[..1]);
    assert!(m.peers(8).is_empty());
    m.ends([192, 0, 2, 42], 5900);
    assert!(m.peers(60).is_empty(), "announced a minute after it left");
    // That end was used up: the same ends again are a new connection.
    m.ends([192, 0, 2, 42], 5900);
    assert_eq!(m.peers(61).len(), 1);

    // A server that keeps a dead connection open is heard of late. One that
    // closed its side first lingers in the tables (TIME-WAIT) and leaves
    // with no notice yet; one whose notice came while it still showed
    // (closed here, the other end silent) has none to come.
    let mut m2 = Machine::new("vnc_late");
    let listen = listening(ANY, 5900, 0, 31);
    m2.rows(&[listen.clone(), viewer_in(5900, "06")]);
    assert_eq!(m2.poll(0), [("VNC", 5900)]);
    m2.rows(std::slice::from_ref(&listen));
    assert!(m2.peers(60).is_empty());
    m2.ends([192, 0, 2, 42], 5900);
    assert!(
        m2.peers(1000).is_empty(),
        "its end, a quarter of an hour on"
    );
    m2.rows(&[listen.clone(), viewer_in(5900, "05")]);
    assert_eq!(m2.poll(1001), [("VNC", 5900)]);
    m2.ends([192, 0, 2, 42], 5900);
    assert!(m2.peers(1002).is_empty());
    m2.rows(std::slice::from_ref(&listen));
    assert!(m2.peers(1060).is_empty());
    // So the same ends again are a new viewer, and not that one's end.
    m2.ends([192, 0, 2, 42], 5900);
    assert_eq!(m2.peers(1061).len(), 1);

    // Closed abruptly, the kernel's notice has lost the viewer's port: it
    // is still reported, once, and reads as a connection, not a log line.
    let mut m3 = Machine::new("vnc_abrupt");
    m3.rows(std::slice::from_ref(&listen));
    let abrupt = |m: &mut Machine| {
        m.watch.ended.push(Ends {
            local_ip: [10, 0, 0, 5].into(),
            local: 5900,
            ip: [192, 0, 2, 42].into(),
            remote: 0,
        })
    };
    abrupt(&mut m3);
    let found = m3.peers(0);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].state, found[0].remote), ("ENDED", 0));
    assert!(!found[0].from_log());
    let line = found[0].detail();
    assert!(
        line.contains("(TCP)") && line.contains("remote=192.0.2.42:0"),
        "{line}"
    );
    // One the tables showed is that one: while it shows, and after.
    m3.rows(&[listen.clone(), viewer(5900)]);
    assert_eq!(m3.poll(1), [("VNC", 5900)]);
    abrupt(&mut m3);
    assert!(m3.peers(2).is_empty());
    m3.rows(&[listen.clone(), viewer(5900)]);
    assert!(m3.peers(3).is_empty());
    m3.rows(std::slice::from_ref(&listen));
    assert!(m3.peers(4).is_empty());
    abrupt(&mut m3);
    assert!(m3.peers(5).is_empty());
    abrupt(&mut m3);
    assert_eq!(m3.peers(6).len(), 1, "and the next is someone new");

    // Ports nobody watches, and addresses that are left alone, stay quiet.
    m.ends([192, 0, 2, 42], 8080);
    assert!(m.peers(62).is_empty());
    m.cfg.allow_bocal = true;
    m.ends([10, 23, 1, 3], 5900);
    assert!(m.peers(63).is_empty());
    assert_eq!(m.watch.ignored.len(), 1);
    assert_eq!(m.watch.ignored[0].0.state, "ENDED");

    // Other services are caught the same way; with their watching off, not.
    let mut m = Machine::new("ssh_brief");
    m.ends([192, 0, 2, 42], 22);
    assert_eq!(m.poll(0), [("SSH", 22)]);
    m.cfg.watch_ssh = false;
    m.ends([192, 0, 2, 44], 22);
    assert!(m.poll(1).is_empty());

    // The log's line for the same brief viewer pairs with it: one report.
    let mut m = Machine::new("vnc_brief_log");
    m.rows(&[listening(ANY, 5900, 0, 31)]);
    m.log("");
    assert!(m.peers(0).is_empty());
    m.log("17/12/2026 09:05:00 Got connection from client 192.0.2.42\n");
    m.ends([192, 0, 2, 42], 5900);
    assert_eq!(m.peers(1).len(), 1);
    assert!(m.peers(2).is_empty());
}

/// Only so many reported connections are remembered once they left: past
/// that the oldest is forgotten, and its end reads as someone new.
#[test]
fn unit_forgets_the_oldest_of_too_many_connections_that_left() {
    let mut m = Machine::new("most_gone");
    m.rows(&[viewer(5900)]);
    assert_eq!(m.poll(0), [("VNC", 5900)]);
    m.rows(&[]);
    assert!(m.peers(1).is_empty());
    assert_eq!(m.watch.gone.len(), 1);

    // As many again as are remembered, from other ports of the same place.
    let port = |n: usize| 1000 + n as u16;
    let crowd: Vec<String> = (0..MOST_GONE)
        .map(|n| viewer(5900).replacen(":C738 ", &format!(":{:04X} ", port(n)), 1))
        .collect();
    m.rows(&crowd);
    assert_eq!(m.peers(2).len(), MOST_GONE);
    m.rows(&[]);
    assert!(m.peers(3).is_empty());
    assert_eq!(m.watch.closed.len(), MOST_GONE);
    assert_eq!(m.watch.gone.len(), MOST_GONE);

    // The crowd's ends are no news; the first one's was forgotten.
    for n in [0, MOST_GONE - 1] {
        m.watch.ended.push(Ends {
            local_ip: [10, 0, 0, 5].into(),
            local: 5900,
            ip: [192, 0, 2, 42].into(),
            remote: port(n),
        });
    }
    assert!(m.peers(4).is_empty());
    m.ends([192, 0, 2, 42], 5900);
    assert_eq!(m.peers(5).len(), 1);
}

#[test]
fn unit_reads_the_kernels_notice_of_an_ended_connection() {
    // A netlink header, then family, state, timer, retrans, ports, addresses.
    fn notice(
        kind: u16,
        family: u8,
        state: u8,
        local: u16,
        remote: u16,
        a: &[u8],
        b: &[u8],
    ) -> Vec<u8> {
        let mut body = vec![family, state, 0, 0];
        body.extend(local.to_be_bytes());
        body.extend(remote.to_be_bytes());
        for ip in [a, b] {
            let mut bytes = ip.to_vec();
            bytes.resize(16, 0);
            body.extend(bytes);
        }
        body.resize(72 + 9, 0); // and attributes after, to an odd length
        let mut all = ((16 + body.len()) as u32).to_ne_bytes().to_vec();
        all.extend(kind.to_ne_bytes());
        all.extend([0u8; 10]);
        all.extend(body);
        all.resize((all.len() + 3) & !3, 0);
        all
    }
    let v4 = notice(20, 2, 7, 5900, 51000, &[10, 0, 0, 5], &[192, 0, 2, 42]);
    let mapped = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 0, 2, 43];
    let v6 = notice(21, 10, 1, 6001, 51001, &mapped, &mapped);
    let listening = notice(20, 2, 10, 5900, 0, &[0; 4], &[0; 4]);
    let unbound = notice(20, 2, 7, 5900, 0, &[10, 0, 0, 5], &[0; 4]);
    let other = notice(3, 2, 7, 5900, 51000, &[10, 0, 0, 5], &[192, 0, 2, 42]);
    let all = [v4.clone(), other, listening, v6, unbound].concat();
    let found = ended::parse(&all);
    assert_eq!(found.len(), 2, "{found:?}");
    let ip = |a: [u8; 4]| IpAddr::from(a);
    assert_eq!(
        (
            found[0].local_ip,
            found[0].local,
            found[0].ip,
            found[0].remote
        ),
        (ip([10, 0, 0, 5]), 5900, ip([192, 0, 2, 42]), 51000)
    );
    // IPv4 carried over IPv6 reads as IPv4, as in the tables.
    assert_eq!((found[1].ip, found[1].local), (ip([192, 0, 2, 43]), 6001));
    // Cut short, or with a length that lies: what is whole, and no panic.
    for cut in 0..v4.len() - 3 {
        assert!(ended::parse(&v4[..cut]).is_empty());
    }
    let mut lies = v4.clone();
    lies[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
    assert!(ended::parse(&lies).is_empty());
    lies[..4].copy_from_slice(&3u32.to_ne_bytes());
    assert!(ended::parse(&lies).is_empty());
}

/// `cargo test --lib hears_the_kernel -- --ignored`
#[test]
#[ignore = "needs a kernel that announces connections ending"]
fn live_hears_the_kernel_about_a_real_connection_ending() {
    // Where the kernel offers no notices there is nothing to check.
    let Some(mut notices) = ended::Notices::open() else {
        return;
    };
    let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let port = listener.local_addr().unwrap().port();
    let client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (served, _) = listener.accept().unwrap();
    drop((client, served));
    let mut found = Vec::new();
    for _ in 0..200 {
        notices.take(&mut found);
        if found.iter().any(|end: &Ends| end.local == port) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no notice for port {port}: {found:?}");
}
