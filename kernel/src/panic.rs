use core::panic::PanicInfo;
use core::fmt::Write;
use crate::serial;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // Disable interrupts to prevent further issues
    x86_64::instructions::interrupts::disable();

    serial::puts("\n!!! KERNEL PANIC !!!\n");

    // Try to print the full panic info via fmt::Write
    serial::with_port(|port| {
        let _ = write!(port, "{}\n", info);
    });

    serial::puts("System halted.\n");

    loop {
        x86_64::instructions::hlt();
    }
}
