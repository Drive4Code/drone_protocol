use comm_protocol::{Packet, View, MESSAGE_LENGTH, SEGMENT_SIZE};
use std::env::args;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc};
use std::time::{Duration, Instant};

use tudelft_arm_qemu_runner::Runner;

mod mutex;

use crate::mutex::Mutex;
use crate::sender::{
    is_location_packet_correct, recompose_step_index, send_packet_awaiting_same_packet,
    send_segment_awaiting_location,
};
mod sender;
use comm_protocol::stream_parser;
const BUF_SIZE: usize = MESSAGE_LENGTH;

fn print_help() {
    eprintln!(
        "
        help - Print the help screen
        view map - change the view to show the map
        view counter - change the view to show the counter
        toggle - toggle between map and counter
        step x:y - make a step in the x and y directions
        steps - print the total number of steps from the board
        reset - Reset board to initial state
        quit | exit
        "
    );
}

fn parse_command(line: &str, current_view: &mut View) -> Result<Option<Packet>, ()> {
    let mut parts = line.split_whitespace();
    let Some(cmd) = parts.next() else {
        return Ok(None);
    };
    match cmd {
        "help" => {
            print_help();
            Ok(None)
        }
        "view" => {
            let Some(arg) = parts.next() else {
                eprintln!("Usage: view map|counter");
                return Err(());
            };
            let view = match arg {
                "map" => View::First,
                "counter" | "count" => View::Second,
                _ => {
                    eprintln!("Unknown view '{arg}'. Use map|counter");
                    return Err(());
                }
            };
            *current_view = view.clone();
            Ok(Some(Packet::ChangeView { index: 0, view }))
        }
        "step" => {
            let Some(arg) = parts.next() else {
                eprintln!("Usage: step x:y");
                return Err(());
            };
            let index = 0u8;

            let semicolon_index = match arg.find(':') {
                Some(index) => index,
                _ => {
                    eprintln!("Usage: step x:y");
                    return Err(());
                }
            };
            let x_tmp = &arg[0..semicolon_index];
            let x: i8 = match x_tmp.parse::<i8>() {
                Ok(val) => val,
                Err(_) => {
                    eprintln!("Invalid x value!");
                    return Err(());
                }
            };
            let y_tmp = &arg[semicolon_index + 1..];
            let y: i8 = match y_tmp.parse::<i8>() {
                Ok(val) => val,
                Err(_) => {
                    eprintln!("Invalid y value!");
                    return Err(());
                }
            };

            Ok(Some(Packet::Step { index: index, x, y }))
        }
        "steps" => Ok(Some(Packet::Location {
            index: 0,
            x: 0,
            y: 0,
        })),
        "toggle" => {
            let next = match current_view {
                View::First => View::Second,
                View::Second => View::First,
            };
            *current_view = next.clone();
            Ok(Some(Packet::ChangeView {
                index: 0,
                view: next,
            }))
        }
        "reset" => Ok(Some(Packet::Reset { index: 0 })),
        "quit" | "exit" => Ok(None),
        _ => {
            eprintln!("Unknown command: '{cmd}'. Type 'help'.");
            Err(())
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let binary = match args().nth(1) {
        Some(p) => p,
        None => {
            eprintln!(
                "Usage: embedded-assignment-runner <path-to-firmware.elf>\n\nExample:\n  cargo run -p embedded-assignment-runner --release -- ./target/thumbv7m-none-eabi/debug/embedded-assignment-embedded"
            );
            return Ok(());
        }
    };
    let mut runner: Runner = Runner::new(&binary, false)?;

    let segment: [Packet; SEGMENT_SIZE] = [Packet::Step {
        index: 0,
        x: 2,
        y: 1,
    }];

    // handshake byte used by the embedded side before it starts protocol parsing
    runner.stream.write_all(&[0])?;
    runner.stream.set_nonblocking(true).unwrap();

    // all bytes go through this mutex to prevent weird 5byte packets.
    let shared_stream = Arc::new(Mutex::new(runner.stream.try_clone()?));

    // when a command is sent, pause the segment loop briefly so the embedded receiver isn't bombarded mid segment.
    let pause_until = Arc::new(Mutex::new(Instant::now()));
    // dbg!(runner.stream.write_timeout());
    // receive up to MESSAGE_LENGTH bytes
    let mut receive_buf = [0u8; BUF_SIZE];
    let mut old_location_packet = Packet::Location {
        index: 0,
        x: 0,
        y: 0,
    };

    // we send changeview packets directly from the command thread via a cloned stream
    let running = Arc::new(AtomicBool::new(true));
    {
        let s = shared_stream.lock();
        s.set_nonblocking(true).ok();
    }

    {
        let running = Arc::clone(&running);
        let shared_stream = Arc::clone(&shared_stream);
        let pause_until = Arc::clone(&pause_until);

        let mut current_view = View::First;
        print_help();
        eprintln!("Type commands anytime\n");
        let stdin = io::stdin();
        while running.load(Ordering::Relaxed) {
            eprint!("> ");
            let _ = io::stderr().flush();

            let mut line = String::new();
            if stdin.read_line(&mut line).is_err() {
                continue;
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line == "quit" || line == "exit" {
                running.store(false, Ordering::Relaxed);
                break;
            }
            match parse_command(line, &mut current_view) {
                Ok(Some(Packet::Step { index, x, y })) => {
                    let new_location_packet = send_segment_awaiting_location(
                        &[Packet::Step { index, x, y }],
                        &mut runner,
                        &mut receive_buf,
                    );
                    let packet_to_send = match is_location_packet_correct(
                        &old_location_packet,
                        &new_location_packet,
                        &[Packet::Step { index, x, y }],
                    ) {
                        true => {
                            old_location_packet = new_location_packet;
                            Packet::Ok { index: 0 }
                        }
                        false => Packet::No { index: 0 },
                    };
                    send_packet_awaiting_same_packet(&mut runner, &mut receive_buf, packet_to_send);
                }
                Ok(Some(Packet::Location { index, x, y })) => {
                    let mut until = pause_until.lock();
                    *until = Instant::now() + Duration::from_millis(250);

                    // serialize the write with the segment loop
                    let bytes = Packet::Location { index, x, y }.to_bytes();
                    let mut s = shared_stream.lock();
                    let _ = s.write_all(&bytes);
                    let _ = s.flush();

                    recompose_step_index(&mut runner, &mut receive_buf);
                }
                Ok(Some(pkt)) => {
                    // pause the segment loop briefly so the view change packet doesn't
                    // land in the middle of a segment/location exchange
                    let mut until = pause_until.lock();
                    *until = Instant::now() + Duration::from_millis(250);

                    match pkt {
                        Packet::Reset { index: _ } => {
                            old_location_packet = Packet::Location {
                                index: 0,
                                x: 0,
                                y: 0,
                            };
                        }
                        _ => (),
                    }
                    // serialize the write with the segment loop
                    let bytes = pkt.to_bytes();
                    let mut s = shared_stream.lock();
                    let _ = s.write_all(&bytes);
                    let _ = s.flush();
                    eprintln!("(sent: {:?})", pkt);
                }
                Ok(None) => {}
                Err(()) => {}
            }
        }
    }

    // loop {
    //     if !running.load(Ordering::Relaxed) {
    //         break;
    //     }

    //     // if a command was just sent, yield for a moment
    //     {
    //         let until = *pause_until.lock().unwrap();
    //         if Instant::now() < until {
    //             thread::sleep(Duration::from_millis(10));
    //             continue;
    //         }
    //     }

    //     // dbg!("RUNNER");
    //     let new_location_packet =
    //         send_segment_awaiting_location(&segment, &mut runner, &mut receive_buf);
    //     let packet_to_send = match is_location_packet_correct(
    //         &old_location_packet,
    //         &new_location_packet,
    //         &segment,
    //     ) {
    //         true => {
    //             old_location_packet = new_location_packet;
    //             Packet::Ok { index: 0 }
    //         }
    //         false => Packet::No { index: 0 },
    //     };
    //     send_packet_awaiting_same_packet(&mut runner, &mut receive_buf, packet_to_send);
    // }

    Ok(())
    // return Ok(());

    // loop {
    //     let num_received = runner.stream.read(&mut receive_buf)?;
    //     // get the portion we actually received
    //     let received = &receive_buf[0..num_received];
    //     // print it (without newline)
    //     print!("{:?}", received);
    //     // flush to show what's printed without having to print a newline
    //     stdout().lock().flush().unwrap();

    //     // send back the bytes to the Stellaris board
    //     runner.stream.write_all(received)?;
    // }
}
