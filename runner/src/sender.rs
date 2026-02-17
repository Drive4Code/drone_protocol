use std::io;
use std::io::{stdout, Read, Write};

use comm_protocol::{
    accumulate, apply_step_delta, packets_to_bytestream, Packet, SEGMENT_BYTE_SIZE, SEGMENT_SIZE,
};
use tudelft_arm_qemu_runner::Runner;

use crate::stream_parser::StreamParser;
use crate::BUF_SIZE;

#[allow(dead_code)]
fn read_exact_packet(runner: &mut Runner, receive_buffer: &mut [u8]) -> io::Result<()> {
    let mut filled = 0;
    while filled < BUF_SIZE {
        match runner.stream.read(&mut receive_buffer[filled..BUF_SIZE]) {
            Ok(0) => continue,
            Ok(read_tmp) => filled += read_tmp,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
        if filled != 0 && !Packet::is_valid_start_char(&receive_buffer[0]) {
            filled = 0;
            receive_buffer.iter_mut().for_each(|val| *val = 0u8);
        }
    }
    Ok(())
}

fn read_next_packet_resync(
    runner: &mut Runner,
    parser: &mut StreamParser,
    scratch: &mut [u8],
) -> io::Result<Packet> {
    loop {
        if let Some(pkt) = parser.next_packet() {
            return Ok(pkt);
        }

        match runner.stream.read(scratch) {
            Ok(0) => continue,
            Ok(n) => parser.push_bytes(&scratch[..n]),
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
}

pub fn recompose_step_index(runner: &mut Runner, receive_buffer: &mut [u8]) {
    let mut total_step_bytes: [u8; 4] = [0; 4];
    let mut parser = StreamParser::new();

    loop {
        let pkt = match read_next_packet_resync(runner, &mut parser, receive_buffer) {
            Ok(pkt) => pkt,
            Err(e) => {
                eprintln!("read error: {e}");
                continue;
            }
        };

        match pkt {
            Packet::Location { index, x, y } => {
                if index == 3 {
                    total_step_bytes[0] = x;
                    total_step_bytes[1] = y;
                } else if index == 4 {
                    total_step_bytes[2] = x;
                    total_step_bytes[3] = y;
                    let location = u32::from_be_bytes(total_step_bytes);
                    eprintln!("Board total steps: {location}");
                    break;
                }
            }
            other => {
                // println!("Wrong packet type received: {:?}", other);
            }
        }
    }
}

pub fn is_location_packet_correct(
    previous_location: &Packet,
    location_packet: &Packet,
    correct_segment: &[Packet],
) -> bool {
    assert_eq!(correct_segment.len(), SEGMENT_SIZE);

    let (x_prev, y_prev) = match previous_location {
        Packet::Location { index: _, x, y } => (*x, *y),
        _ => unreachable!(),
    };

    let (x_from_packet, y_from_packet) = match location_packet {
        Packet::Location { index: _, x, y } => (*x, *y),
        _ => return false,
    };

    let (dx, dy) = accumulate(correct_segment)
        .expect("Segment delta accumulation should never fail (i8 wrap?)");
    let Ok((x_expected, y_expected)) = apply_step_delta(x_prev, y_prev, dx, dy) else {
        return false;
    };

    x_from_packet == x_expected && y_from_packet == y_expected
}

/// Continuosly send the current segment, until a location packet has been recevied
pub fn send_segment_awaiting_location(
    segment_to_send: &[Packet],
    runner: &mut Runner,
    receive_buffer: &mut [u8],
) -> Packet {
    assert_eq!(segment_to_send.len(), SEGMENT_SIZE);

    let to_send: [u8; SEGMENT_BYTE_SIZE] = packets_to_bytestream(segment_to_send);
    if let Err(e) = runner.stream.write_all(&to_send[0..SEGMENT_BYTE_SIZE]) {
        eprintln!("Error writing to QEMU stream: {e}");
        stdout().lock().flush().ok();
    }

    let mut parser = StreamParser::new();
    loop {
        let pkt = match read_next_packet_resync(runner, &mut parser, receive_buffer) {
            Ok(pkt) => pkt,
            Err(_) => continue,
        };

        match pkt {
            Packet::Location { index, x, y } => return Packet::Location { index, x, y },
            _other => {
                // ignore unrelated packets and keep searching
            }
        }
    }
}

pub fn send_packet_awaiting_same_packet(
    runner: &mut Runner,
    receive_buffer: &mut [u8],
    packet_to_send: Packet,
) {
    stdout().lock().flush().ok();
    let _ = runner.stream.write_all(&packet_to_send.to_bytes());

    let mut parser = StreamParser::new();
    loop {
        let pkt = match read_next_packet_resync(runner, &mut parser, receive_buffer) {
            Ok(pkt) => pkt,
            Err(_) => continue,
        };

        if pkt == packet_to_send {
            break;
        }
    }
    stdout().lock().flush().ok();
}
