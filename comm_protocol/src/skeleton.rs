#![allow(dead_code)]

use core::convert::TryInto;
use core::fmt::{self};
use core::result::Result::{self, Err, Ok};
use serde::de::value::BytesDeserializer;
use serde::de::value::Error;
use serde::{Deserialize, Serialize, de::Visitor};

use crate::{MESSAGE_LENGTH, Packet, View, crc16_ccitt_false};

impl View {
    fn from_u8(input: u8) -> Result<Self, ()> {
        match input {
            0 => Ok(Self::First),
            1 => Ok(Self::Second),
            _ => Err(()),
        }
    }

    fn to_u8(&self) -> u8 {
        match self {
            Self::First => 0,
            Self::Second => 1,
        }
    }
}

impl Packet {
    pub fn parse(input: &[u8]) -> Result<Self, Error> {
        Self::deserialize(BytesDeserializer::<Error>::new(input))
    }
    pub fn to_bytes(&self) -> [u8; MESSAGE_LENGTH] {
        let mut result = [0u8; MESSAGE_LENGTH];
        // Postcard's to_slice uses Serialize internally, so that we meet the ann...wonderful requirement 9
        postcard::to_slice(&self.convert_to_bytes(), &mut result).unwrap();
        result
    }

    pub fn convert_to_bytes(&self) -> [u8; MESSAGE_LENGTH] {
        let mut result: [u8; MESSAGE_LENGTH] = [0u8; MESSAGE_LENGTH];
        match self {
            Self::Step { index, x, y } => {
                result[0] = 0x73;
                result[1] = *index;
                result[2] = *x as u8;
                result[3] = *y as u8;
                result[MESSAGE_LENGTH - 1] = 0x53;
            }
            Self::Location { index, x, y } => {
                result[0] = 0x6C;
                result[1] = *index;
                result[2] = *x;
                result[3] = *y;
                result[MESSAGE_LENGTH - 1] = 0x4C;
            }
            Self::ChangeView { index, view } => {
                // use a different delimiter for changeview
                result[0] = 0x76; // 'v'
                result[1] = *index;
                result[2] = view.to_u8();
                result[3] = view.to_u8();
                result[MESSAGE_LENGTH - 1] = 0x56; // 'V'
            }
            Self::Ok { index } => {
                result[0] = 0x6B;
                result[1] = *index;
                result[2] = 0;
                result[3] = 0;
                result[MESSAGE_LENGTH - 1] = 0x4B;
            }
            Self::No { index } => {
                result[0] = 0x6E;
                result[1] = *index;
                result[2] = 0;
                result[3] = 0;
                result[MESSAGE_LENGTH - 1] = 0x4E;
            }
            Self::Reset { index } => {
                result[0] = 0x72; // 'r'
                result[1] = *index;
                result[2] = 0;
                result[3] = 0;
                result[MESSAGE_LENGTH - 1] = 0x52; // 'R'
            }
        }

        // crc covers all bytes except the crc bytes themselves and the end
        // 0 = start, 1 = index, 2 = data0, 3 = data1, 4 = crc_hi, 5 = crc_lo, 6 = end
        let crc = crc16_ccitt_false(&result[..(MESSAGE_LENGTH - 3)]);
        result[MESSAGE_LENGTH - 3] = (crc >> 8) as u8;
        result[MESSAGE_LENGTH - 2] = (crc & 0xFF) as u8;
        result
    }

    fn is_x_in_range(input: u8) -> bool {
        if input < 128 {
            return true;
        }
        false
    }
    fn is_y_in_range(input: u8) -> bool {
        if input < 64 {
            return true;
        }
        false
    }

    fn is_step_x_in_range(input: u8) -> bool {
        // interpret as i8
        // all i8 values are valid for x in-128, 127
        let _ = input as i8;
        true
    }

    fn is_step_y_in_range(input: u8) -> bool {
        // interpret as i8 and restrict to -64, 64
        let y = input as i8;
        (-64..=64).contains(&y)
    }

    fn new_step(index: u8, x: u8, y: u8) -> Self {
        Self::Step {
            index,
            x: x as i8,
            y: y as i8,
        }
    }
    fn new_location(index: u8, x: u8, y: u8) -> Self {
        Self::Location { index, x, y }
    }
    fn new_change_view(index: u8, view: View) -> Self {
        Self::ChangeView { index, view }
    }
    fn new_no(index: u8) -> Self {
        Self::No { index }
    }
    fn new_ok(index: u8) -> Self {
        Self::Ok { index }
    }

    pub fn get_index(&self) -> u8 {
        return *match self {
            Self::ChangeView { index, .. } => index,
            Self::Location { index, .. } => index,
            Self::Step { index, .. } => index,
            Self::Ok { index } => index,
            Self::No { index } => index,
            Self::Reset { index } => index,
        };
    }
    /// Returns the next index that should be sent by the board as a location packet
    pub fn get_next_expected_location_index(&self) -> u8 {
        match self {
            Self::Location { index, .. } => {
                return (*index + 1) as u8;
            }
            _ => unreachable!(),
        }
    }

    pub fn is_valid_start_char(input: &u8) -> bool {
        if [0x73, 0x6C, 0x6B, 0x6E, 0x76, 0x72].contains(input) {
            return true;
        }
        false
    }
}

impl<'de> Deserialize<'de> for Packet {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct PacketVisitor;

        impl<'de> Visitor<'de> for PacketVisitor {
            type Value = Packet;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a fixed length byte array representing a packet")
            }

            fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                if v.len() != MESSAGE_LENGTH {
                    return Err(E::invalid_length(v.len(), &"Expected 7 bytes"));
                }
                // Match on the first and last byte to understand what kind of message this is
                let input: [u8; MESSAGE_LENGTH] = v
                    .try_into()
                    .expect("The length of this slice should have been checked earlier");
                let index = input[1];
                let x = input[2];
                let y = input[3];

                // verify CRC
                let expected_crc = crc16_ccitt_false(&input[..(MESSAGE_LENGTH - 3)]);
                let got_crc = 
                    ((input[MESSAGE_LENGTH - 3] as u16) << 8) | (input[MESSAGE_LENGTH - 2] as u16);
                if expected_crc != got_crc {
                    return Err(E::invalid_value(
                        serde::de::Unexpected::Unsigned(got_crc as u64),
                        &"crc mismatch",
                    ));
                }

                let end_delimiter = input[MESSAGE_LENGTH - 1];
                let result = match input[0] {
                    0x73 => {
                        // Step packet
                        if end_delimiter != 0x53 {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(end_delimiter as u64),
                                &"Expected 0x53 (S) closing byte",
                            ));
                        }
                        if !Packet::is_step_x_in_range(x) {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Signed(x as i64),
                                &"Expected x to be in the range -128 to 127",
                            ));
                        }
                        if !Packet::is_step_y_in_range(y) {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Signed(y as i64),
                                &"Expected y to be in the range -64 to 64",
                            ));
                        }
                        Packet::new_step(index, x, y)
                    }
                    0x6C => {
                        // Location packet
                        if end_delimiter != 0x4C {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(end_delimiter as u64),
                                &"Expected 0x4C (L) closing byte",
                            ));
                        }
                        if ![3, 4].contains(&index) && !Packet::is_x_in_range(x) {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(x as u64),
                                &"Expected x to be in the range 0 to 127",
                            ));
                        }
                        if ![3, 4].contains(&index) && !Packet::is_y_in_range(y) {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(y as u64),
                                &"Expected y to be in the range 0 to 64",
                            ));
                        }
                        Packet::new_location(index, x, y)
                    }
                    0x76 => {
                        // View packet
                        if end_delimiter != 0x56 {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(end_delimiter as u64),
                                &"Expected 0x56 (V) closing byte",
                            ));
                        }
                        if x != y {
                            // Redundancy check failed
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(y as u64),
                                &"Expected third field to be equal to fourth field for redundancy",
                            ));
                        }
                        let view = match View::from_u8(x) {
                            Ok(view) => view,
                            Err(_) => {
                                return Err(E::invalid_value(
                                    serde::de::Unexpected::Unsigned(x as u64),
                                    &"Expected view to exist",
                                ));
                            }
                        };
                        Packet::ChangeView { index, view }
                    }
                    0x6B => {
                        // OK Packet
                        if end_delimiter != 0x4B {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(end_delimiter as u64),
                                &"Expected 0x4B (K) closing byte",
                            ));
                        }
                        Packet::Ok { index }
                    }
                    0x6E => {
                        // NO Packet
                        if end_delimiter != 0x4E {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(end_delimiter as u64),
                                &"Expected 0x4E (N) closing byte",
                            ));
                        }
                        Packet::No { index }
                    }
                    0x72 => {
                        // Reset packet
                        if end_delimiter != 0x52 {
                            return Err(E::invalid_value(
                                serde::de::Unexpected::Unsigned(end_delimiter as u64),
                                &"Expected 0x52 (R) closing byte",
                            ));
                        }
                        Packet::Reset { index }
                    }
                    _ => {
                        return Err(E::invalid_value(
                            serde::de::Unexpected::Unsigned(input[0] as u64),
                            &"Expected 0x73, 0x6C, 0x76, 0x6B, 0x6E, or 0x72",
                        ));
                    }
                };
                Ok(result)
            }
        }

        deserializer.deserialize_bytes(PacketVisitor)
    }
}

impl Serialize for Packet {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let bytes = self.convert_to_bytes();
        serializer.serialize_bytes(&bytes)
    }
}
