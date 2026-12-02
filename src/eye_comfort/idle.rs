//! How long since the last keyboard or mouse input, from the X server's
//! screen-saver extension (MIT-SCREEN-SAVER), for counting time away as an
//! eye break.

use std::time::Duration;

/// A connection to the X server kept open between checks (one a second).
#[derive(Default)]
pub struct IdleClock {
    conn: Option<(x11rb::rust_connection::RustConnection, u32)>,
}

impl IdleClock {
    /// Time since the last input, or zero when it can't be told (no X
    /// server, no extension): then nothing counts as a break by itself.
    pub fn idle(&mut self) -> Duration {
        if cfg!(test) {
            return Duration::ZERO;
        }
        match self.query() {
            Some(ms) => Duration::from_millis(u64::from(ms)),
            None => {
                // Try a fresh connection next time.
                self.conn = None;
                Duration::ZERO
            }
        }
    }

    fn query(&mut self) -> Option<u32> {
        use x11rb::protocol::screensaver::ConnectionExt as _;
        if self.conn.is_none() {
            let (conn, screen) = x11rb::rust_connection::RustConnection::connect(None).ok()?;
            let root = x11rb::connection::Connection::setup(&conn)
                .roots
                .get(screen)?
                .root;
            self.conn = Some((conn, root));
        }
        let (conn, root) = self.conn.as_ref()?;
        let reply = conn.screensaver_query_info(*root).ok()?.reply().ok()?;
        Some(reply.ms_since_user_input)
    }
}
