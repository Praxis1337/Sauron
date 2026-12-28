//! What the kernel tells of watched files (inotify), as it is read from the
//! watch's descriptor.

pub(crate) struct Event<'a> {
    /// The number of the watch it's about.
    pub wd: i32,
    /// What happened (`IN_CREATE` and the like).
    pub mask: u32,
    /// The file's name in the watched folder; empty when it's about what is
    /// watched itself.
    pub name: &'a [u8],
}

/// The bytes before an event's name: watch, mask, cookie and name length.
const HEADER: usize = 16;

/// The events in `buffer`, all of what one read gave.
pub(crate) fn events(buffer: &[u8]) -> impl Iterator<Item = Event<'_>> {
    let mut rest = buffer;
    std::iter::from_fn(move || {
        let (header, after) = rest.split_at_checked(HEADER)?;
        let word = |i: usize| u32::from_ne_bytes(header[i..i + 4].try_into().expect("4 bytes"));
        // Padded with NULs.
        let (name, next) = after.split_at((word(12) as usize).min(after.len()));
        let end = name.iter().rposition(|b| *b != 0).map_or(0, |at| at + 1);
        rest = next;
        Some(Event {
            wd: word(0) as i32,
            mask: word(4),
            name: &name[..end],
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(wd: i32, mask: u32, name: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for word in [wd as u32, mask, 0, name.len() as u32] {
            bytes.extend(word.to_ne_bytes());
        }
        bytes.extend(name);
        bytes
    }

    #[test]
    fn events_are_read_one_after_the_other_without_their_padding() {
        let read = |bytes: &[u8]| {
            let found = events(bytes).map(|e| (e.wd, e.mask, e.name.to_vec()));
            found.collect::<Vec<_>>()
        };
        let mut bytes = record(3, libc::IN_CREATE, b"a file.png\0\0\0\0\0\0");
        bytes.extend(record(4, libc::IN_IGNORED, b""));
        let first = (3, libc::IN_CREATE, b"a file.png".to_vec());
        let both = [first, (4, libc::IN_IGNORED, Vec::new())];
        assert_eq!(read(&bytes), both);
        assert!(read(&[]).is_empty());
        // One cut off in its header isn't read; in its name, as far as it is.
        bytes.extend(&record(5, 1, b"x")[..10]);
        assert_eq!(read(&bytes), both);
        let cut = &record(5, 1, b"long name")[..HEADER + 4];
        assert_eq!(read(cut), [(5, 1, b"long".to_vec())]);
    }
}
