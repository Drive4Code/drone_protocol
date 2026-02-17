#![cfg_attr(not(test), no_std)]
use core::array::from_fn;

use serde::Serialize;

pub const MESSAGE_LENGTH: usize = 7; // Initial delimiter | index | x OR view | y OR copy of view | checksum byte 1 | checksum byte 2 | closing delimiter
pub const SEGMENT_SIZE: usize = 1;
pub const SEGMENT_BYTE_SIZE: usize = MESSAGE_LENGTH * SEGMENT_SIZE;
mod sender;
mod skeleton;
pub mod stream_parser;

pub use stream_parser::StreamParser;

/// CRC-16/CCITT-FALSE
/// - poly: 0x1021
/// - init: 0xFFFF
/// - refin: false
/// - refout: false
/// - xorout: 0x0000
pub fn crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}
#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
pub enum View {
    First,
    Second,
}

#[derive(Debug, PartialEq)]
pub enum Packet {
    Step { index: u8, x: i8, y: i8 },
    Location { index: u8, x: u8, y: u8 },
    ChangeView { index: u8, view: View },
    Ok { index: u8 },
    No { index: u8 },
    Reset { index: u8 },
}
// #[panic_handler]
// fn panic(info: &PanicInfo) -> ! {
//     // just go into an infinite loop if it does
//     loop {}
// }

/// Convert a slice of packets to a byte stream
pub fn packets_to_bytestream(packets: &[Packet]) -> [u8; SEGMENT_BYTE_SIZE] {
    let mut result = [0u8; SEGMENT_BYTE_SIZE];
    for i in 0..SEGMENT_SIZE {
        let serialized = packets[i].to_bytes();
        for j in 0..MESSAGE_LENGTH {
            result[(i * MESSAGE_LENGTH) + j] = serialized[j];
        }
    }
    result
}
/// Convert a byte stream to a slice of packets
pub fn bytestream_to_packets(bytes: &[u8]) -> Result<[Packet; SEGMENT_SIZE], (u8, u8, u8, u8, u8)> {
    assert_eq!(bytes.len(), SEGMENT_BYTE_SIZE);
    let mut result: [Packet; SEGMENT_SIZE] = from_fn(|_| Packet::No { index: 0 });
    let mut index = 0;
    while index < SEGMENT_SIZE {
        let rel_index = index * MESSAGE_LENGTH;
        result[index] = match Packet::parse(&bytes[rel_index..(rel_index + MESSAGE_LENGTH)]) {
            Ok(val) => val,
            _ => {
                return Err((
                    bytes[rel_index],
                    bytes[rel_index + 1],
                    bytes[rel_index + 2],
                    bytes[rel_index + 3],
                    bytes[rel_index + 4],
                ));
            }
        };
        index += 1;
    }
    Ok(result)
}

/// Helper function that sums and returns the sum of all x and y packet values.
/// Assumptions:
/// All packets are Step packets
/// The size of the passed in list has been checked beforehand
pub fn accumulate(packet_list: &[Packet]) -> Result<(i8, i8), (i8, i8)> {
    let mut acc_x: i8 = 0;
    let mut acc_y: i8 = 0;
    for packet in packet_list {
        match *packet {
            Packet::Step { index: _, x, y } => {
                acc_x += x;
                acc_y += y;
            }
            _ => unreachable!(),
        }
    }
    Ok((acc_x, acc_y))
}

/// Apply a signed (dx, dy) to an unsigned (x, y) position.
/// Returns Err if the result would go out of the valid display bounds.
pub fn apply_step_delta(
    x: u8,
    y: u8,
    dx: i8,
    dy: i8,
) -> Result<(u8, u8), (i8, i8, i8, i8)> {
    let nx = (x as i16) + (dx as i16);
    let ny = (y as i16) + (dy as i16);

    // screen bounds (based on existing Location validation)
    if !(0..=127).contains(&nx) || !(0..=63).contains(&ny) {
        return Err((x as i8, y as i8, dx, dy));
    }
    Ok((nx as u8, ny as u8))
}

#[cfg(all(
    test,
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod test {
    use crate::{MESSAGE_LENGTH, Packet, View, crc16_ccitt_false};

    fn with_crc(mut msg: [u8; MESSAGE_LENGTH]) -> [u8; MESSAGE_LENGTH] {
        let crc = crc16_ccitt_false(&msg[..(MESSAGE_LENGTH - 3)]);
        msg[MESSAGE_LENGTH - 3] = (crc >> 8) as u8;
        msg[MESSAGE_LENGTH - 2] = (crc & 0xFF) as u8;
        msg
    }

    #[test]
    fn crc_detects_corruption() {
        let mut msg = with_crc([0x6C, 0, 1, 1, 0, 0, 0x4C]);
        msg[2] ^= 0b0000_0001;
        assert!(Packet::parse(&msg).is_err());
    }

    #[test]
    fn parse_correct_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = with_crc([0x73, 0, 1, 1, 0, 0, 0x53]);
        let packet: Packet = Packet::parse(&raw_step).unwrap();
        dbg!(&packet);
        assert_eq!(
            packet,
            Packet::Step {
                index: 0,
                x: 1,
                y: 1
            }
        );
    }
    #[test]
    fn parse_correct_negative_step() {
        let raw_step: [u8; MESSAGE_LENGTH] =
            with_crc([0x73, 0, (-120i8 as u8), (-50i8 as u8), 0, 0, 0x53]);
        let packet: Packet = Packet::parse(&raw_step).unwrap();
        dbg!(&packet);
        assert_eq!(
            packet,
            Packet::Step {
                index: 0,
                x: -120,
                y: -50
            }
        );
    }
    #[test]
    fn parse_incorrect_low_negative_x_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x73, 0, (-128i8 as u8), 1, 0, 0, 0x53];
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_low_negative_y_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x73, 0, 1, (-64i8 as u8), 0, 0, 0x53];
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_high_positive_y_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x73, 0, 1, (65i8 as u8), 0, 0, 0x53];
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }

    #[test]
    fn parse_incorect_large_x_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x73, 0, 128, 1, 0, 0, 0x53];
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorect_large_y_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x73, 0, 1, 65, 0, 0, 0x53];
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_starting_char_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x72, 0, 1, 1, 0, 0, 0x53];
        dbg!(&raw_step);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_terminator_step() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x73, 0, 1, 1, 0, 0, 0x54];
        dbg!(&raw_step);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }

    // Location tests
    #[test]
    fn parse_correct_location() {
        let raw_step: [u8; MESSAGE_LENGTH] = with_crc([0x6C, 0, 1, 1, 0, 0, 0x4C]);
        let packet: Packet = Packet::parse(&raw_step).unwrap();
        dbg!(&packet);
        assert_eq!(
            packet,
            Packet::Location {
                index: 0,
                x: 1,
                y: 1
            }
        );
    }

    #[test]
    fn parse_incorect_large_x_location() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x6C, 0, 128, 1, 0, 0, 0x4C];
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorect_large_y_location() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x6C, 0, 1, 65, 0, 0, 0x4C];
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_starting_char_location() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x7C, 0, 1, 1, 0, 0, 0x4C];
        dbg!(&raw_step);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_terminator_location() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x6C, 0, 1, 1, 0, 0, 0x5D];
        dbg!(&raw_step);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }

    // Change view
    #[test]
    fn parse_correct_change_view() {
        let raw_step: [u8; MESSAGE_LENGTH] = with_crc([0x76, 0, 0, 0, 0, 0, 0x56]);
        let packet: Packet = Packet::parse(&raw_step).unwrap();
        dbg!(&packet);
        assert_eq!(
            packet,
            Packet::ChangeView {
                index: 0,
                view: View::First
            }
        );
    }

    #[test]
    fn parse_incorect_large_view() {
        let raw_step: [u8; MESSAGE_LENGTH] = with_crc([0x76, 0, 5, 5, 0, 0, 0x56]);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorect_non_redundant_view() {
        let raw_step: [u8; MESSAGE_LENGTH] = with_crc([0x76, 0, 1, 2, 0, 0, 0x56]);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_starting_char_view() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x74, 0, 1, 1, 0, 0, 0x56];
        dbg!(&raw_step);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }
    #[test]
    fn parse_incorrect_terminator_view() {
        let raw_step: [u8; MESSAGE_LENGTH] = [0x76, 0, 1, 1, 0, 0, 0x58];
        dbg!(&raw_step);
        let packet = Packet::parse(&raw_step).is_err();

        // dbg!(&packet.to_string());
        // let exp = <serde::de::value::Error as Error>::invalid_value(
        //     serde::de::Unexpected::Signed(129),
        //     &"Expected x to be in the range 0 to 127",
        // );
        // dbg!(&exp.to_string());
        // assert!(false);

        assert!(packet);
    }

    // OK Tests
    #[test]
    fn parse_correct_ok() {
        assert!(Packet::parse(&with_crc([0x6B, 0, 0, 0, 0, 0, 0x4B])).is_ok());
    }
    #[test]
    fn parse_incorrect_starting_char_ok() {
        assert!(Packet::parse(&[0x6E, 0, 0, 0, 0, 0, 0x4B]).is_err());
    }
    #[test]
    fn parse_incorrect_end_char_ok() {
        assert!(Packet::parse(&[0x6B, 0, 0, 0, 0, 0, 0x4C]).is_err());
    }
    // Reset packet
    #[test]
    fn parse_correct_reset() {
        assert!(Packet::parse(&with_crc([0x72, 0, 0, 0, 0, 0, 0x52])).is_ok());
    }
    #[test]
    fn parse_incorrect_starting_char_reset() {
        assert!(Packet::parse(&[0x71, 0, 0, 0, 0, 0, 0x52]).is_err());
    }
    #[test]
    fn parse_incorrect_end_char_reset() {
        assert!(Packet::parse(&[0x72, 0, 0, 0, 0, 0, 0x50]).is_err());
    }

    // Other tests
    #[test]
    fn parse_and_unparse() {
        let packet = Packet::Step {
            index: 22,
            x: 3,
            y: 4,
        };
        let wrong_packet = Packet::Step {
            index: 23,
            x: 3,
            y: 4,
        };
        assert_ne!(packet, Packet::parse(&wrong_packet.to_bytes()).unwrap());
        assert_eq!(packet, Packet::parse(&packet.to_bytes()).unwrap());
    }
}
