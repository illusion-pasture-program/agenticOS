use uart_16550::SerialPort;
use spin::Mutex;
use x86_64::instructions::port::Port;

const COM1_BASE: u16 = 0x3F8;

static SERIAL: Mutex<Option<SerialPort>> = Mutex::new(None);

pub fn init() {
    let mut port = unsafe { SerialPort::new(COM1_BASE) };
    port.init();
    *SERIAL.lock() = Some(port);
}

/// Write a string to serial (blocking).
pub fn puts(s: &str) {
    if let Some(ref mut port) = *SERIAL.lock() {
        for byte in s.bytes() {
            port.send(byte);
        }
    }
}

/// Write a single byte to serial.
pub fn put_byte(b: u8) {
    if let Some(ref mut port) = *SERIAL.lock() {
        port.send(b);
    }
}

/// Non-blocking read: returns Some(byte) if data available, None otherwise.
pub fn try_read() -> Option<u8> {
    // Check LSR (Line Status Register) bit 0 = data ready
    let lsr: u8 = unsafe { Port::<u8>::new(COM1_BASE + 5).read() };
    if lsr & 1 != 0 {
        let data: u8 = unsafe { Port::<u8>::new(COM1_BASE).read() };
        Some(data)
    } else {
        None
    }
}

/// Execute a closure with mutable access to the serial port (for fmt::Write).
pub fn with_port<F: FnOnce(&mut SerialPort)>(f: F) {
    if let Some(ref mut port) = *SERIAL.lock() {
        f(port);
    }
}
