use pc_keyboard::{layouts, DecodedKey, HandleControl, Keyboard, ScancodeSet1};
use spin::Mutex;

static STATE: Mutex<KeyboardState> = Mutex::new(KeyboardState::new());

struct KeyboardState {
    // Keyboard decoder is initialized lazily via init()
    initialized: bool,
    // Ring buffer for decoded characters
    buf: [u8; 256],
    head: usize,
    tail: usize,
}

impl KeyboardState {
    const fn new() -> Self {
        Self {
            initialized: false,
            buf: [0; 256],
            head: 0,
            tail: 0,
        }
    }

    fn push(&mut self, c: u8) {
        let next_head = (self.head + 1) % 256;
        if next_head != self.tail {
            self.buf[self.head] = c;
            self.head = next_head;
        }
    }

    fn pop(&mut self) -> Option<u8> {
        if self.head == self.tail {
            None
        } else {
            let c = self.buf[self.tail];
            self.tail = (self.tail + 1) % 256;
            Some(c)
        }
    }
}

// We store the keyboard decoder in a separate static because Keyboard isn't const-constructible
static DECODER: Mutex<Option<Keyboard<layouts::Us104Key, ScancodeSet1>>> = Mutex::new(None);

pub fn init() {
    *DECODER.lock() = Some(Keyboard::new(
        ScancodeSet1::new(),
        layouts::Us104Key,
        HandleControl::Ignore,
    ));
    STATE.lock().initialized = true;
}

/// Called from the keyboard interrupt handler. Must be fast.
pub fn handle_scancode(scancode: u8) {
    let mut decoder = DECODER.lock();
    if let Some(ref mut kbd) = *decoder {
        if let Ok(Some(key_event)) = kbd.add_byte(scancode) {
            if let Some(key) = kbd.process_keyevent(key_event) {
                match key {
                    DecodedKey::Unicode(c) => {
                        let b = c as u8;
                        STATE.lock().push(b);
                        // Echo to framebuffer
                        crate::framebuffer::put_char(c);
                        // Echo to serial
                        crate::serial::put_byte(b);
                    }
                    DecodedKey::RawKey(_key) => {
                        // TODO: handle special keys (arrows, etc.)
                    }
                }
            }
        }
    }
}

/// Non-blocking read of the next decoded character.
pub fn try_read() -> Option<u8> {
    STATE.lock().pop()
}
