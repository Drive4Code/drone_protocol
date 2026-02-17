use crate::uart::buffer::Buffer;
use alloc::vec::Vec;
use cortex_m_semihosting::{dbg, hprintln};
use tudelft_lm3s6965_pac::UART0;

#[derive(Debug)]
pub enum UartInterrupt {
    OverrunError,
    BreakError,
    ParityError,
    FramingError,
    ReceiveTimeout,
    Transmit,
    Receive,
}

impl UartInterrupt {
    pub fn get_all_interrupts(uart: &UART0) -> Vec<Self> {
        let mut interrupts_raised: Vec<UartInterrupt> = Vec::new();
        let masked_register = uart.mis.read();
        if masked_register.uart_mis_rxmis().bit() {
            interrupts_raised.push(UartInterrupt::Receive);
        }
        if masked_register.uart_mis_txmis().bit() {
            interrupts_raised.push(UartInterrupt::Transmit);
        }
        if masked_register.uart_mis_rtmis().bit() {
            interrupts_raised.push(UartInterrupt::ReceiveTimeout);
        }
        if masked_register.uart_mis_femis().bit() {
            interrupts_raised.push(UartInterrupt::FramingError);
        }
        if masked_register.uart_mis_pemis().bit() {
            interrupts_raised.push(UartInterrupt::ParityError);
        }
        if masked_register.uart_mis_bemis().bit() {
            interrupts_raised.push(UartInterrupt::BreakError);
        }
        if masked_register.uart_mis_oemis().bit() {
            interrupts_raised.push(UartInterrupt::OverrunError);
        }
        interrupts_raised
    }

    pub fn handle_rx_interrupt(uart: &UART0, rx_buffer: &mut Buffer) {
        let rx_fifo_enabled = uart.lcrh.read().uart_lcrh_fen().bit();
        if rx_fifo_enabled {
            while uart.fr.read().uart_fr_rxfe().bit_is_clear() {
                // Read data from receive FIFO until it becomes clear
                let data = uart.dr.read().uart_dr_data().bits();
                // hprintln!("0x{}", data);
                let _ = rx_buffer.write(data); // Ignore error if buffer full (data loss)
            }
        } else {
            // rx fifo is not enabled. Read just once
            // this is wrong, does not work yet
            let _ = rx_buffer.write(uart.dr.read().uart_dr_data().bits());
        }
        uart.icr.write(|icr| icr.uart_icr_rxic().set_bit());
        uart.icr.write(|icr| icr.uart_icr_rtic().set_bit());
    }

    pub fn handle_tx_interrupt(uart: &UART0, tx_buffer: &mut Buffer) {
        let tx_fifo_enabled = uart.lcrh.read().uart_lcrh_fen().bit();
        if tx_fifo_enabled {
            // Read data from tx FIFO until it becomes clear
            while uart.fr.read().uart_fr_txff().bit_is_clear() {
                if let Some(val_to_write) = tx_buffer.read() {
                    uart.dr
                        .write(|w| unsafe { w.uart_dr_data().bits(val_to_write) });
                } else {
                    uart.im.modify(|_, w| w.uart_im_txim().clear_bit());
                    break;
                }
            }
        } else {
            // tx fifo is not enabled. Write just once
            // this is wrong, does not work yet
            if let Some(val_to_write) = tx_buffer.read() {
                uart.dr
                    .write(|w| unsafe { w.uart_dr_data().bits(val_to_write) });
            }
        }
        uart.icr.write(|icr| icr.uart_icr_txic().set_bit());
    }

    pub fn handle_interrupt(&self, uart: &UART0, rx_buffer: &mut Buffer, tx_buffer: &mut Buffer) {
        match self {
            Self::Receive | Self::ReceiveTimeout => {
                UartInterrupt::handle_rx_interrupt(uart, rx_buffer)
            }
            Self::Transmit => UartInterrupt::handle_tx_interrupt(uart, tx_buffer),
            _ => (),
        }
    }

    pub fn handle_all_interrupts(
        input: &Vec<UartInterrupt>,
        uart: &UART0,
        rx_buffer: &mut Buffer,
        tx_buffer: &mut Buffer,
    ) {
        for interrupt in input {
            interrupt.handle_interrupt(uart, rx_buffer, tx_buffer);
        }
    }

    pub fn clear_interrupt(&self, uart: &UART0) {
        match self {
            Self::BreakError => uart.icr.write(|icr| icr.uart_icr_beic().set_bit()),
            Self::FramingError => uart.icr.write(|icr| icr.uart_icr_feic().set_bit()),
            Self::OverrunError => uart.icr.write(|icr| icr.uart_icr_oeic().set_bit()),
            Self::ParityError => uart.icr.write(|icr| icr.uart_icr_peic().set_bit()),
            Self::Receive => uart.icr.write(|icr| icr.uart_icr_rxic().set_bit()),
            Self::ReceiveTimeout => uart.icr.write(|icr| icr.uart_icr_rtic().set_bit()),
            Self::Transmit => uart.icr.write(|icr| icr.uart_icr_txic().set_bit()),
        }
    }

    pub fn clear_all_interrupts(interrupts: Vec<Self>, uart: &UART0) {
        for interrupt in interrupts {
            interrupt.clear_interrupt(uart);
        }
    }
}
