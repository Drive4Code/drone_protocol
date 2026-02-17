#![no_std]
#![no_main] // enable the alloc crate. Only works if an allocator is provided.
use crate::receiver::{compute_new_location_packet, message_received_packet, LocationCheck};
use core::array::from_fn;
use core::u32;
extern crate alloc;
use comm_protocol::{Packet, View, SEGMENT_SIZE};
use embedded_alloc::LlffHeap as Heap;

#[global_allocator]
static HEAP: Heap = Heap::empty();

extern crate cortex_m_rt as rt;
extern crate tudelft_lm3s6965_pac as _;

use crate::uart::Uart;
use alloc::vec::Vec;
use core::arch::asm;
use cortex_m_semihosting::hprintln;
use drawing::brightness::Brightness;
use drawing::screen::Screen;
use rt::entry;
use tudelft_lm3s6965_pac::Peripherals;

mod drawing;
mod exceptions;
mod receiver;
mod uart;

mod mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
enum UiView {
    Map,
    Counter,
}

// flag to check u32 value for count
const COUNTER_U32_MAX: bool = false;

fn draw_str(screen: &mut Screen, mut x: u8, y: u8, brightness: Brightness, s: &str) {
    for &b in s.as_bytes() {
        screen.draw_ascii(x, y, brightness, b);
        x = x.saturating_add(8);
    }
}

fn draw_u8_dec(screen: &mut Screen, x: u8, y: u8, brightness: Brightness, mut n: u8) {
    let mut buf = [0u8; 3];
    let mut len = 0usize;
    if n == 0 {
        buf[0] = b'0';
        len = 1;
    } else {
        while n > 0 {
            buf[len] = b'0' + (n % 10);
            len += 1;
            n /= 10;
        }
    }
    let start_x = x;
    let mut x = start_x;
    for i in (0..len).rev() {
        screen.draw_ascii(x, y, brightness, buf[i]);
        x = x.saturating_add(8);
    }
}

fn draw_u32_dec(screen: &mut Screen, x: u8, y: u8, brightness: Brightness, mut n: u32) {
    let mut buf = [0u32; 10];
    let mut len = 0usize;
    if n == 0 {
        buf[0] = b'0' as u32;
        len = 1;
    } else {
        while n > 0 {
            buf[len] = b'0' as u32 + (n % 10);
            len += 1;
            n /= 10;
        }
    }
    let start_x = x;
    let mut x = start_x;
    for i in (0..len).rev() {
        screen.draw_ascii(x, y, brightness, buf[i] as u8);
        x = x.saturating_add(8);
    }
}

fn render_map_view(screen: &mut Screen) {
    screen.clear(Brightness::WHITE);
    draw_str(screen, 0, 0, Brightness::BLACK, "MAP");

    // single pixel so we can always tell redraw happened.
    screen.draw_pixel(127, 0, Brightness::BLACK);
}

fn render_map_with_points(screen: &mut Screen, points: &[(u8, u8)]) {
    render_map_view(screen);
    for &(x, y) in points {
        screen.draw_pixel(x, y, Brightness::BLACK);
    }
}

fn render_counter_view(screen: &mut Screen, count: u32) {
    screen.clear(Brightness::WHITE);
    draw_str(screen, 0, 0, Brightness::BLACK, "COUNTER");
    draw_str(screen, 0, 20, Brightness::BLACK, "STEPS:");
    let val = if COUNTER_U32_MAX { u32::MAX } else { count };
    draw_u32_dec(screen, 48, 20, Brightness::BLACK, val);

    // different pattern than map.
    screen.draw_pixel(127, 0, Brightness::BLACK);
    screen.draw_pixel(127, 1, Brightness::BLACK);
}

#[entry]
fn main() -> ! {
    // hprintln is kind of like cheating. On real hardware this is (usually)
    // not possible, but because we are running inside an emulator, we can
    // actually talk to the emulator and print to the stdout fo the emulator.
    // This is useful for debugging, but again: it doesn't work on real hardware.
    {
        use core::mem::MaybeUninit;
        const HEAP_SIZE: usize = 1024;
        static mut HEAP_MEM: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];
        // SAFETY: This heap initialization must only be ran as the start of the code, and is required
        // to initialize the heap and for the vectors that we use in the drawing function. No post-or pre
        // conditions must hold, expect for the intrinsic fact that this shall only execute at the start of
        // the program.
        unsafe { HEAP.init(&raw mut HEAP_MEM as usize, HEAP_SIZE) }
    }

    hprintln!("board (receiver) started");
    let mut dp = Peripherals::take().unwrap();

    // initialize the screen for drawing
    let mut screen = Screen::new(&mut dp.SSI0, &mut dp.GPIO_PORTC);
    screen.clear(Brightness::WHITE);

    // initialize the UART.
    let uart = Uart::new(dp.UART0);

    // and write something to be received by the runner
    // writeln!(&mut uart, "Hello, World!").unwrap();

    // while true, see if we received new bytes (you should make it so
    // uart receives trigger an interrupt which push to some kind of
    // buffer so this read operation works)

    let mut parser = comm_protocol::StreamParser::new();
    let mut receive_scratch = [0u8; 1];
    let mut segment_packets_received = [false; SEGMENT_SIZE];
    let mut location_check: Option<LocationCheck> = None;
    let mut segment: [Packet; SEGMENT_SIZE] = from_fn(|_| Packet::No { index: 99 });
    let mut steps_made: u32 = 0;
    let mut reset = false;
    let mut send_steps = false;
    let mut last_location_packet: Packet = Packet::Location {
        index: 0,
        x: 0,
        y: 0,
    };

    let mut current_view = UiView::Map;
    // view switch can restore the map now
    let mut prev_points: Vec<(u8, u8)> = Vec::new();
    prev_points.push((0, 0));
    render_map_with_points(&mut screen, &prev_points);

    loop {
        // dbg!("BOARD");
        while let Some(b) = uart.read() {
            receive_scratch[0] = b;
            parser.push_bytes(&receive_scratch);

            while let Some(pkt) = parser.next_packet() {
                // handle changeview immediately
                if let Packet::ChangeView { index: _, view } = pkt {
                    current_view = match view {
                        View::First => UiView::Map,
                        View::Second => UiView::Counter,
                    };

                    uart.flush();

                    // reset segment receiver state so the view command doesn't come in the middle
                    // of a segment exchange and immediately get interfered by ongoing map
                    // plotting. The runner will resend the segment
                    segment = from_fn(|_| Packet::No { index: 99 });
                    segment_packets_received = [false; SEGMENT_SIZE];
                    location_check = None;

                    match current_view {
                        UiView::Map => render_map_with_points(&mut screen, &prev_points),
                        UiView::Counter => render_counter_view(&mut screen, steps_made),
                    }

                    // ack, tell the runner we applied the view
                    uart.write(&Packet::Ok { index: 0 }.to_bytes());

                    continue;
                }

                // everything else goes through the existing receiver logic
                message_received_packet(
                    pkt,
                    &mut location_check,
                    &mut segment,
                    &mut segment_packets_received,
                    &mut send_steps,
                    &mut reset,
                );
            }
            if reset {
                last_location_packet = Packet::Location {
                    index: 0,
                    x: 0,
                    y: 0,
                };
                prev_points = Vec::new();
                steps_made = 0;
                match current_view {
                    UiView::Map => render_map_with_points(&mut screen, &prev_points),
                    UiView::Counter => render_counter_view(&mut screen, steps_made),
                }
                reset = false;
            }

            if send_steps {
                let bytes: [u8; 4] = steps_made.to_be_bytes();
                // dbg!(bytes);
                uart.write(
                    &Packet::Location {
                        index: 3,
                        x: bytes[0],
                        y: bytes[1],
                    }
                    .to_bytes(),
                );
                uart.write(
                    &Packet::Location {
                        index: 4,
                        x: bytes[2],
                        y: bytes[3],
                    }
                    .to_bytes(),
                );
                send_steps = false;
            }

            if !segment_packets_received.contains(&false) {
                match location_check.as_ref() {
                    // Segment complete, continuosly send the location - stage 2
                    None => {
                        //hprintln!("[board] Segment completed - Stage 2");
                        match compute_new_location_packet(&segment, &last_location_packet) {
                            Ok(locatie_packet) => {
                                uart.write(&locatie_packet.to_bytes());
                                //hprintln!("[board] New location packet sent");
                            }
                            Err(_) => {
                                uart.write(&last_location_packet.to_bytes());
                                //hprintln!("[board] Error occured. Old location packet sent");
                            }
                        };
                    }
                    // Location was actually checked - Stage 3
                    Some(location_check_outcome) => {
                        //hprintln!("[receiver] Location was checked");
                        if *location_check_outcome == LocationCheck::Positive {
                            //hprintln!("[receiver] The location check was a success");
                            last_location_packet =
                                compute_new_location_packet(&segment, &last_location_packet)
                                    .expect("This should have been checked in a previous stage");

                            // update view
                            let count: u32 = match last_location_packet {
                                Packet::Location { index, .. } => index as u32,
                                _ => 0,
                            };
                            // Always remember the current location so the map can be restored
                            // even if we were in Counter view while moving.
                            let (x, y) = match last_location_packet {
                                Packet::Location { x, y, .. } => (x, y),
                                _ => (0, 0),
                            };
                            prev_points.push((x, y));
                            match current_view {
                                UiView::Map => {
                                    // plot the current location as a pixel
                                    screen.draw_pixel(x, y, Brightness::BLACK);
                                }
                                UiView::Counter => {
                                    render_counter_view(&mut screen, count);
                                }
                            }

                            //hprintln!("Stage 4 - Sending OK...");
                            // Stage 4 - Send an OK until a step packet will be received
                            uart.flush();
                            uart.write(&Packet::Ok { index: 0 }.to_bytes());
                            steps_made += 1;
                        } else {
                            //hprintln!("[receiver] The location check was NOT a success");
                            // Stage 4 - Send a NO until a step packet will be received received
                            //hprintln!("Stage 4 - Sending NO...");
                            uart.flush();
                            uart.write(&Packet::No { index: 0 }.to_bytes());
                        }
                        // Reset the receiver after a location check
                        uart.flush();
                        segment = from_fn(|_| Packet::No { index: 99 });
                        segment_packets_received = [false; SEGMENT_SIZE];
                    }
                }
            }

            // hprintln!("0x{:x}", b);

            // match b {
            //     b'\r' => {}
            //     b'\n' => {
            //         x = 10;
            //         y = y.saturating_add(16);
            //     }
            //     _ => {
            //         screen.draw_ascii(x, y, Brightness::BLACK, b);
            //         x = x.saturating_add(8);
            //         if x > 120 {
            //             x = 10;
            //             y = y.saturating_add(16);
            //         }
            //     }
            // }
        }

        unsafe { asm!("wfi") }
    }
}
