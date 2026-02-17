use core::result::Result::{self, Err, Ok};

use crate::{Packet, SEGMENT_SIZE, accumulate};

/// Check if location is what was expected
pub fn is_location_correct(segment_sent: &[Packet], received_location_packet: &Packet) -> bool {
    assert_eq!(segment_sent.len(), SEGMENT_SIZE);
    let (dx, dy) = match accumulate(segment_sent) {
        Ok(val) => val,
        Err(_) => return false,
    };

    let (received_x, received_y) = match received_location_packet {
        Packet::Location { index: _, x, y } => (*x, *y),
        _ => unreachable!(),
    };

    // This helper is used in the "sender stage 1" tests where the location packet
    // is expected to represent the applied movement, so we compare against the
    // segment delta after converting it into an absolute u8 for that stage.
    let expected_x = match dx.try_into() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let expected_y = match dy.try_into() {
        Ok(v) => v,
        Err(_) => return false,
    };

    if received_x != expected_x || received_y != expected_y {
        return false;
    }
    true
}

// pub trait Sender {
//     fn send_segment(segment_to_send: &[u8]) -> Result<(), ()>;
// }

#[cfg(all(
    test,
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod test {
    use std::array::from_fn;

    use crate::{Packet, SEGMENT_SIZE, accumulate, sender::is_location_correct};

    #[test]
    fn sender_stage_1_wait_for_location() {
        let segment: [Packet; SEGMENT_SIZE] = from_fn(|index| Packet::Step {
            index: index as u8,
            x: 8,
            y: 8,
        });
        let _locatie = Packet::Location {
            index: 0,
            x: 0,
            y: 0,
        };
        assert_eq!(accumulate(&segment).unwrap(), (8, 8));
        assert!(is_location_correct(
            &segment,
            &Packet::Location {
                index: 1,
                x: 8,
                y: 8
            }
        ));
    }
}
