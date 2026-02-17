use crate::{Packet, MESSAGE_LENGTH};

/// works in `no_std`, Feed bytes with `push_bytes`,
/// then call `next_packet` until it returns `None`
///
/// Recovery strategy:
/// - discard bytes until the first byte could be a valid start delimiter
/// - try parsing a full message length frame
/// - on parse/crc failure, shift by 1 and retry
pub struct StreamParser {
    buf: [u8; MESSAGE_LENGTH * 2],
    len: usize,
}

impl Default for StreamParser {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamParser {
    pub const fn new() -> Self {
        Self {
            buf: [0u8; MESSAGE_LENGTH * 2],
            len: 0,
        }
    }

    /// push bytes into the internal buffer
    ///
    /// if the buffer would overflow, we keep the newest bytes
    pub fn push_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.len < self.buf.len() {
                self.buf[self.len] = b;
                self.len += 1;
            } else {
                // shift left by 1 and append
                self.buf.copy_within(1.., 0);
                self.buf[self.buf.len() - 1] = b;
            }
        }
    }

    /// attempt to parse the next valid packet from buffered bytes
    pub fn next_packet(&mut self) -> Option<Packet> {
        let mut i = 0usize;

        while i + MESSAGE_LENGTH <= self.len {
            if !Packet::is_valid_start_char(&self.buf[i]) {
                i += 1;
                continue;
            }

            let candidate = &self.buf[i..i + MESSAGE_LENGTH];
            if let Ok(pkt) = Packet::parse(candidate) {
                // consume everything up to and including this frame
                let consume = i + MESSAGE_LENGTH;
                self.buf.copy_within(consume..self.len, 0);
                self.len -= consume;
                return Some(pkt);
            }

            // false start/crc failure, resync by shifting 1
            i += 1;
        }

        // drop any scanned prefix i
        if i > 0 {
            self.buf.copy_within(i..self.len, 0);
            self.len -= i;
        }

        None
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod tests {
    use super::*;

    #[test]
    fn recovers_after_noise_and_corruption_across_chunks() {
        let good1 = Packet::Ok { index: 7 }.to_bytes();

        let mut bad = Packet::Ok { index: 8 }.to_bytes();
        bad[1] ^= 0xFF; // crc must fail

        let good2 = Packet::No { index: 9 }.to_bytes();

        let mut p = StreamParser::new();

        // chunked input: noise then partial frame
        p.push_bytes(&[0x00, 0xFF]);
        assert_eq!(p.next_packet(), None);

        p.push_bytes(&good1[..3]);
        assert_eq!(p.next_packet(), None);

        p.push_bytes(&good1[3..]);
        assert_eq!(p.next_packet(), Some(Packet::Ok { index: 7 }));

        // feed corruption + noise
        p.push_bytes(&[0xAA]);
        p.push_bytes(&bad);
        assert_eq!(p.next_packet(), None);

        // later good frame should still be recoverable
        p.push_bytes(&[0xBB, 0xCC]);
        p.push_bytes(&good2);
        assert_eq!(p.next_packet(), Some(Packet::No { index: 9 }));
    }
}
