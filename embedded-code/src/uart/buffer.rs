use comm_protocol::SEGMENT_BYTE_SIZE;
use cortex_m_semihosting::dbg;

// reserve one slot to distinguish full/empty, add 1 so full segment fits
pub const BUFFER_SIZE: usize = SEGMENT_BYTE_SIZE;

pub struct Buffer {
    buf: [Option<u8>; BUFFER_SIZE],
    write_index: usize,
    read_index: usize,
    full: bool,
}

impl Buffer {
    pub const fn new() -> Self {
        Self {
            buf: [None; BUFFER_SIZE],
            write_index: 0,
            read_index: 0,
            full: false,
        }
    }

    pub fn write(&mut self, value: u8) -> () {
        // dbg!(value);
        // dbg!(self.read_index, self.write_index, next_write);

        if self.full {
            // dbg!("FULL.");
            return; // buffer full
        }
        let write_index = self.write_index;
        let next_write = (write_index + 1) % BUFFER_SIZE;
        if self.read_index == next_write {
            self.full = true;
        }

        self.buf[write_index] = Some(value);
        self.write_index = next_write;
    }

    pub fn read(&mut self) -> Option<u8> {
        let read_index = self.read_index;
        let res = self.buf[read_index];
        if res.is_some() {
            self.buf[read_index] = None;
            self.full = false;
            self.read_index = (read_index + 1) % BUFFER_SIZE;
        }
        res
    }

    pub fn flush(&mut self) {
        self.buf = [None; BUFFER_SIZE];
        self.read_index = 0;
        self.write_index = 0;
    }
}
