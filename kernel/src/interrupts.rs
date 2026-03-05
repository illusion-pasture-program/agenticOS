use x86_64::structures::idt::{InterruptDescriptorTable, InterruptStackFrame, PageFaultErrorCode};
use pic8259::ChainedPics;
use spin::{Lazy, Mutex};
use crate::gdt;

pub const PIC_1_OFFSET: u8 = 32;
pub const PIC_2_OFFSET: u8 = PIC_1_OFFSET + 8;

pub static PICS: Mutex<ChainedPics> =
    Mutex::new(unsafe { ChainedPics::new(PIC_1_OFFSET, PIC_2_OFFSET) });

#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum InterruptIndex {
    Timer = PIC_1_OFFSET,
    Keyboard = PIC_1_OFFSET + 1,
}

static IDT: Lazy<InterruptDescriptorTable> = Lazy::new(|| {
    let mut idt = InterruptDescriptorTable::new();

    // CPU exceptions
    idt.breakpoint.set_handler_fn(breakpoint_handler);
    idt.general_protection_fault.set_handler_fn(gpf_handler);
    unsafe {
        idt.double_fault
            .set_handler_fn(double_fault_handler)
            .set_stack_index(gdt::DOUBLE_FAULT_IST_INDEX);
    }
    idt.page_fault.set_handler_fn(page_fault_handler);

    // Hardware interrupts — Timer (IRQ0) and Keyboard (IRQ1)
    idt[InterruptIndex::Timer as u8].set_handler_fn(timer_handler);
    idt[InterruptIndex::Keyboard as u8].set_handler_fn(keyboard_handler);

    // Catch-all for any other PIC IRQ (IRQ2-IRQ15 = vectors 34-47)
    for i in (PIC_1_OFFSET + 2)..=(PIC_2_OFFSET + 7) {
        idt[i].set_handler_fn(spurious_handler);
    }

    idt
});

pub fn init() {
    unsafe {
        // Mask ALL PIC interrupts before doing anything
        x86_64::instructions::port::Port::<u8>::new(0x21).write(0xFF);
        x86_64::instructions::port::Port::<u8>::new(0xA1).write(0xFF);
    }

    IDT.load();

    unsafe {
        PICS.lock().initialize();

        // Clear any stale keyboard data
        let _ = x86_64::instructions::port::Port::<u8>::new(0x60).read();

        // Unmask only Timer (IRQ0) and Keyboard (IRQ1)
        x86_64::instructions::port::Port::<u8>::new(0x21).write(0xFC);
        x86_64::instructions::port::Port::<u8>::new(0xA1).write(0xFF);
    }
}

// ── Exception Handlers ──

extern "x86-interrupt" fn breakpoint_handler(_stack_frame: InterruptStackFrame) {
    crate::serial::puts("[EXCEPTION] Breakpoint\n");
}

extern "x86-interrupt" fn gpf_handler(
    stack_frame: InterruptStackFrame,
    error_code: u64,
) {
    crate::serial::puts("[EXCEPTION] General Protection Fault\n");
    crate::serial::puts("[GPF] error_code=0x");
    print_hex(error_code);
    crate::serial::puts("\n");
    // Print instruction pointer
    crate::serial::puts("[GPF] rip=0x");
    print_hex(stack_frame.instruction_pointer.as_u64());
    crate::serial::puts("\n");
    loop {
        x86_64::instructions::hlt();
    }
}

fn print_hex(val: u64) {
    let hex = b"0123456789abcdef";
    let mut buf = [0u8; 16];
    let mut v = val;
    for i in (0..16).rev() {
        buf[i] = hex[(v & 0xF) as usize];
        v >>= 4;
    }
    // Skip leading zeros
    let mut start = 0;
    while start < 15 && buf[start] == b'0' {
        start += 1;
    }
    for &b in &buf[start..] {
        crate::serial::put_byte(b);
    }
}

extern "x86-interrupt" fn double_fault_handler(
    _stack_frame: InterruptStackFrame,
    _error_code: u64,
) -> ! {
    crate::serial::puts("[EXCEPTION] DOUBLE FAULT\n");
    loop {
        x86_64::instructions::hlt();
    }
}

extern "x86-interrupt" fn page_fault_handler(
    _stack_frame: InterruptStackFrame,
    _error_code: PageFaultErrorCode,
) {
    crate::serial::puts("[EXCEPTION] PAGE FAULT\n");
    loop {
        x86_64::instructions::hlt();
    }
}

// ── Hardware Interrupt Handlers ──

extern "x86-interrupt" fn timer_handler(_stack_frame: InterruptStackFrame) {
    unsafe {
        PICS.lock()
            .notify_end_of_interrupt(InterruptIndex::Timer as u8);
    }
}

extern "x86-interrupt" fn keyboard_handler(_stack_frame: InterruptStackFrame) {
    use x86_64::instructions::port::Port;

    let scancode: u8 = unsafe { Port::new(0x60).read() };
    crate::keyboard::handle_scancode(scancode);

    unsafe {
        PICS.lock()
            .notify_end_of_interrupt(InterruptIndex::Keyboard as u8);
    }
}

extern "x86-interrupt" fn spurious_handler(_stack_frame: InterruptStackFrame) {
    // Acknowledge the interrupt and move on
    unsafe {
        PICS.lock()
            .notify_end_of_interrupt(PIC_1_OFFSET);
    }
}
