use core::array;
use core::fmt::Write;
use cortex_m_semihosting::dbg;
use tudelft_lm3s6965_pac::interrupt;
use tudelft_lm3s6965_pac::uart0::lcrh::UART_LCRH_WLEN_A;
use tudelft_lm3s6965_pac::UART0;

use crate::mutex::Mutex;
use crate::uart::buffer::Buffer;
use crate::uart::interrupts::UartInterrupt;

mod buffer;
mod interrupts;

static READ_BUFFER: Mutex<Buffer> = Mutex::new(Buffer::new());
static WRITE_BUFFER: Mutex<Buffer> = Mutex::new(Buffer::new());


pub struct Uart {
    handle: UART0,
}

impl Uart {
    pub fn new(uart: UART0) -> Self {
        // dbg!(&ibrd_value);
        // dbg!(&fbrd_value);
        // 1. Disable UART
        uart.ctl.write(|w| w.uart_ctl_uarten().clear_bit());
        // 2. Write the integer portion of the BRD to the UARTIBRD register.
        // SAFETY: according to the docs, this a valid value for this register. This block is
        // necessary to set the DIVINT field during initialization. No specific pre or post conditions are required here since we are
        // running this congruently with the Uart's initialization.
        uart.ibrd
            .write(|w| unsafe { w.uart_ibrd_divint().bits(10) });
        // 3. Write the fractional portion of the BRD to the UARTFBRD register.
        // SAFETY: according to the docs, this a valid value for this register. This block is
        // necessary to set the DIVFRAC field during initialization. No specific pre or post conditions are required here since we are
        // running this congruently with the Uart's initialization.
        uart.fbrd
            .write(|w| unsafe { w.uart_fbrd_divfrac().bits(54) });
        // 4. Write the desired serial parameters to the UARTLCRH register (in this case, a value of
        // 0x0000.0060)
        // SAFETY: according to the docs, this a valid value for this register. This block is
        // necessary to set the LCRH register during initialization. No specific pre or post conditions are required here since we are
        // running this congruently with the Uart's initialization.
        uart.lcrh.write(|w| unsafe { w.bits(0x70) });
        // 5. Unmasking the interrupts we will use by writing to the interrupt mask register
        // SAFETY: according to the docs, this a valid value for this register. This block is
        // necessary to set the interrpt register during initialization. No specific pre or post conditions are required here since we are
        // running this congruently with the Uart's initialization.
        uart.im.write(|w| unsafe { w.bits(0x50) });
        // uart.icr.write(|w| w.uart_icr_beic().set_bit());
        // uart.icr.write(|w| w.uart_icr_feic().set_bit());
        // uart.icr.write(|w| w.uart_icr_oeic().set_bit());
        // uart.icr.write(|w| w.uart_icr_peic().set_bit());
        // uart.icr.write(|w| w.uart_icr_rtic().set_bit());
        // uart.icr.write(|w| w.uart_icr_rxic().set_bit());
        // uart.icr.write(|w| w.uart_icr_txic().set_bit());
        // 6. Set the Receiver FIFO interrupt level to 1/8
        uart.ifls.write(|w| w.uart_ifls_rx().uart_ifls_rx4_8());
        // 7. Enable the UART by setting the UARTEN bit in the UARTCTL register and ensure tx and rx is enabled.
        // SAFETY: according to the docs, this is a valid value for the register. This block is
        // necessary to enable the UARTEN bit. No specific pre or post conditions are to be checked here since we are
        // running this congruently with the Uart's initialization.
        uart.ctl.write(|w| unsafe { w.bits(0x301) });
        // 8. Unmask interrupts
        // SAFETY: according to the docs, this a valid way to unmask interrupts. This block is
        // necessary to unmask the interrupts. No specific pre or post conditions are required here since we are
        // running this congruently with the Uart's initialization.
        unsafe {
            cortex_m::peripheral::NVIC::unmask(tudelft_lm3s6965_pac::Interrupt::UART0);
        }
        Uart { handle: uart }
    }

    fn is_tx_fifo_empty(&self) -> bool {
        self.handle.fr.read().uart_fr_txfe().bit()
    }
    fn is_rx_fifo_empty(&self) -> bool {
        self.handle.fr.read().uart_fr_rxfe().bit()
    }
    fn is_tx_fifo_full(&self) -> bool {
        self.handle.fr.read().uart_fr_txff().bit()
    }
    fn is_rx_fifo_full(&self) -> bool {
        self.handle.fr.read().uart_fr_rxff().bit()
    }

    /// Wait for these conditions before writing:
    ///
    fn write_checks(&self) {
        while !self.handle.ctl.read().uart_ctl_uarten().bit()
            || self.handle.fr.read().uart_fr_busy().bit()
            || self.is_tx_fifo_full()
        {}
    }

    pub fn write(&self, value: &[u8]) {
        cortex_m::interrupt::free(|_| {
            for &b in value {
                let _ = WRITE_BUFFER.lock().write(b); // Ignore error if buffer full
            }
        });
        self.handle.im.modify(|_, w| w.uart_im_txim().set_bit());

        // kickstart the interrupt cycle
        UartInterrupt::handle_tx_interrupt(&self.handle, &mut WRITE_BUFFER.lock());
    }

    pub fn read(&self) -> Option<u8> {
        // returns None for no value present, matches the buffer requirements as given in main.rs
        // FIFO functionality in the ring buffer
        // read_buf()
        // UartInterrupt::handle_rx_interrupt(&self.handle, &mut WRITE_BUFFER.lock());
        cortex_m::interrupt::free(|_| READ_BUFFER.lock().read())
    }

    pub fn flush(&self) {
        // READ_BUFFER.lock().flush();
    }
}

impl Write for Uart {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.write(s.as_bytes());
        Ok(())
    }
}

#[interrupt]
unsafe fn UART0() {
    let uart = tudelft_lm3s6965_pac::Peripherals::steal().UART0;

    // dbg!( READ_BUFFER
    //         .is_locked
    //         .load(core::sync::atomic::Ordering::SeqCst),
    //     WRITE_BUFFER
    //         .is_locked
    //         .load(core::sync::atomic::Ordering::SeqCst)
    // );
    READ_BUFFER.force_release();
    WRITE_BUFFER.force_release();

    // Handle each interrupt separately. First off, learn which interrupts were raised.
    let interrupts_raised = UartInterrupt::get_all_interrupts(&uart);
    // dbg!(&interrupts_raised);

    UartInterrupt::handle_all_interrupts(
        &interrupts_raised,
        &uart,
        &mut READ_BUFFER.lock(),
        &mut WRITE_BUFFER.lock(),
    );

    // Overwrite all data in ring buffer if there still is data
    // while uart.fr.read().uart_fr_rxfe().bit_is_clear() {
    //     let byte = uart.dr.read().uart_dr_data().bits();
    //     // write function currently overwrites data in the ring buffer
    //     write_buf(byte);
    // }
}
