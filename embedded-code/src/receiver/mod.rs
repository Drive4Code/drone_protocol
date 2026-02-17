use core::u8;

use comm_protocol::{accumulate, apply_step_delta, Packet};
use cortex_m_semihosting::hprintln;

#[derive(Debug, PartialEq)]
pub enum LocationCheck {
    Positive,
    Negative,
}

pub fn compute_new_x_y(segment: &[Packet], last_location_packet: &Packet) -> Result<(u8, u8), ()> {
    // hprintln!("Computing new x and y...");
    let (del_x, del_y) = match accumulate(&segment) {
        Ok(res) => res,
        Err((_x, _y)) => {
            return Err(());
        }
    };
    let (x_previous, y_previous) = match last_location_packet {
        Packet::Location { index: _, x, y } => (*x, *y),
        _ => unreachable!(),
    };

    match apply_step_delta(x_previous, y_previous, del_x, del_y) {
        Ok((x, y)) => Ok((x, y)),
        Err(_) => Err(()),
    }
}

pub fn compute_new_location_packet(
    segment: &[Packet],
    last_location_packet: &Packet,
) -> Result<Packet, ()> {
    let (x, y) = match compute_new_x_y(segment, last_location_packet) {
        Ok((x, y)) => (x, y),
        _ => return Err(()),
    };
    Ok(Packet::Location {
        index: last_location_packet.get_next_expected_location_index(),
        x,
        y,
    })
}

pub fn message_received(
    packet_received_raw: &[u8],
    location_check: &mut Option<LocationCheck>,
    segment: &mut [Packet],
    segment_packets_received: &mut [bool],
    byte_index: &mut usize,
    send_steps: &mut bool,
    reset: &mut bool,
) {
    //hprintln!("Full message received");
    // dbg!(&packet_received_raw);
    match Packet::parse(&packet_received_raw) {
        Ok(packet) => {
            message_received_packet(
                packet,
                location_check,
                segment,
                segment_packets_received,
                send_steps,
                reset,
            );
        }
        Err(_) => {
            hprintln!("[receiver] Invalid packet!: {:?}", packet_received_raw);
        }
    };
    *byte_index = 0;
}

/// This allows the UART loop to use a resync parser
pub fn message_received_packet(
    packet: Packet,
    location_check: &mut Option<LocationCheck>,
    segment: &mut [Packet],
    segment_packets_received: &mut [bool],
    send_steps: &mut bool,
    reset: &mut bool,
) {
    match packet {
        Packet::Step { index, x: _, y: _ } => {
            *location_check = None;
            if !segment_packets_received.contains(&false) {
                // segment already complete
            } else {
                segment[index as usize] = packet;
                segment_packets_received[index as usize] = true;
            }
        }
        Packet::Location { 
            index: _,
            x: _,
            y: _,
         } => {
            // request for step count
            *send_steps = true;
        }
        Packet::Ok { index: _ } => {
            if location_check.is_none() {
                *location_check = Some(LocationCheck::Positive);
            }
        }
        Packet::No { index: _ } => {
            if location_check.is_none() {
                *location_check = Some(LocationCheck::Negative);
            }
        }
        Packet::Reset { index: _ } => {
            *reset = true;
        }
        _ => {
            hprintln!("[receiver] Unexpected packet type (ignored): {:?}", packet);
        }
    }
}
