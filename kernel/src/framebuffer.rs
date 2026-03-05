use bootloader_api::info::{FrameBuffer, FrameBufferInfo, PixelFormat};
use core::fmt;
use spin::Mutex;

static WRITER: Mutex<Option<Writer>> = Mutex::new(None);

struct Writer {
    buf: *mut u8,
    len: usize,
    info: FrameBufferInfo,
    col: usize, // current column (in pixels)
    row: usize, // current row (in pixels)
    fg: [u8; 3],
    bg: [u8; 3],
}

// Safety: framebuffer memory is exclusively ours after boot services exit
unsafe impl Send for Writer {}

const CHAR_W: usize = 8;
const CHAR_H: usize = 8;
const LINE_SPACING: usize = 2; // pixels between lines
const CELL_H: usize = CHAR_H + LINE_SPACING;

impl Writer {
    fn new(fb: &'static mut FrameBuffer) -> Self {
        let info = fb.info();
        let buf_slice = fb.buffer_mut();
        let ptr = buf_slice.as_mut_ptr();
        let len = buf_slice.len();

        Writer {
            buf: ptr,
            len,
            info,
            col: 0,
            row: 0,
            fg: [0xFF, 0xFF, 0xFF], // white
            bg: [0x00, 0x10, 0x30], // dark navy
        }
    }

    fn clear(&mut self, r: u8, g: u8, b: u8) {
        self.bg = [r, g, b];
        let bpp = self.info.bytes_per_pixel;
        let total_pixels = self.info.height * self.info.stride;
        for i in 0..total_pixels {
            self.set_pixel_raw(i, r, g, b);
        }
        self.col = 0;
        self.row = 0;
    }

    fn set_pixel_raw(&mut self, pixel_index: usize, r: u8, g: u8, b: u8) {
        let offset = pixel_index * self.info.bytes_per_pixel;
        if offset + self.info.bytes_per_pixel > self.len {
            return;
        }
        let buf = unsafe { core::slice::from_raw_parts_mut(self.buf, self.len) };
        match self.info.pixel_format {
            PixelFormat::Bgr => {
                buf[offset] = b;
                buf[offset + 1] = g;
                buf[offset + 2] = r;
            }
            PixelFormat::Rgb => {
                buf[offset] = r;
                buf[offset + 1] = g;
                buf[offset + 2] = b;
            }
            _ => {
                // grayscale fallback
                buf[offset] = r;
            }
        }
    }

    fn put_pixel(&mut self, x: usize, y: usize, r: u8, g: u8, b: u8) {
        if x < self.info.width && y < self.info.height {
            let idx = y * self.info.stride + x;
            self.set_pixel_raw(idx, r, g, b);
        }
    }

    fn write_char(&mut self, c: char) {
        match c {
            '\n' => {
                self.col = 0;
                self.row += CELL_H;
                self.maybe_scroll();
            }
            '\r' => {
                self.col = 0;
            }
            '\t' => {
                // tab = advance to next 4-char boundary
                let tab_stop = ((self.col / CHAR_W) / 4 + 1) * 4 * CHAR_W;
                self.col = tab_stop;
                if self.col + CHAR_W > self.info.width {
                    self.col = 0;
                    self.row += CELL_H;
                    self.maybe_scroll();
                }
            }
            c => {
                if self.col + CHAR_W > self.info.width {
                    self.col = 0;
                    self.row += CELL_H;
                    self.maybe_scroll();
                }
                self.render_glyph(c, self.col, self.row);
                self.col += CHAR_W;
            }
        }
    }

    fn render_glyph(&mut self, c: char, x: usize, y: usize) {
        let glyph = get_glyph(c);
        for (row, &bits) in glyph.iter().enumerate() {
            for col in 0..8 {
                let on = bits & (1 << col) != 0;
                let (r, g, b) = if on {
                    (self.fg[0], self.fg[1], self.fg[2])
                } else {
                    (self.bg[0], self.bg[1], self.bg[2])
                };
                self.put_pixel(x + col, y + row, r, g, b);
            }
        }
    }

    fn maybe_scroll(&mut self) {
        if self.row + CELL_H <= self.info.height {
            return;
        }
        // Scroll up by CELL_H pixels
        let row_bytes = self.info.stride * self.info.bytes_per_pixel;
        let shift = CELL_H * row_bytes;
        let total = self.info.height * row_bytes;

        let buf = unsafe { core::slice::from_raw_parts_mut(self.buf, self.len) };
        let buf_len = buf.len();
        let copy_len = total.saturating_sub(shift).min(buf_len);
        unsafe {
            core::ptr::copy(buf.as_ptr().add(shift), buf.as_mut_ptr(), copy_len);
        }
        // Clear bottom CELL_H rows
        let clear_end = total.min(buf_len);
        for i in copy_len..clear_end {
            buf[i] = 0;
        }
        self.row -= CELL_H;
    }

    fn puts(&mut self, s: &str) {
        for c in s.chars() {
            self.write_char(c);
        }
    }
}

impl fmt::Write for Writer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.puts(s);
        Ok(())
    }
}

// ── Font (8x8 from font8x8 crate) ──

fn get_glyph(c: char) -> [u8; 8] {
    let idx = c as usize;
    if idx < 128 {
        font8x8::legacy::BASIC_LEGACY[idx]
    } else {
        // Unknown char → filled box
        [0xFF; 8]
    }
}

// ── Public API ──

pub fn init(fb: &'static mut FrameBuffer) {
    let writer = Writer::new(fb);
    *WRITER.lock() = Some(writer);
}

pub fn clear(r: u8, g: u8, b: u8) {
    if let Some(ref mut w) = *WRITER.lock() {
        w.clear(r, g, b);
    }
}

pub fn puts(s: &str) {
    if let Some(ref mut w) = *WRITER.lock() {
        w.puts(s);
    }
}

pub fn put_char(c: char) {
    if let Some(ref mut w) = *WRITER.lock() {
        w.write_char(c);
    }
}
