#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

extern crate alloc;

mod serial;
mod framebuffer;
mod gdt;
mod interrupts;
mod memory;
mod keyboard;
mod panic;
mod fs;
mod agent;
mod pci;
mod net;
mod ai;

use bootloader_api::{entry_point, BootInfo, BootloaderConfig};
use bootloader_api::config::Mapping;

pub static BOOTLOADER_CONFIG: BootloaderConfig = {
    let mut config = BootloaderConfig::new_default();
    config.mappings.physical_memory = Some(Mapping::Dynamic);
    config
};

entry_point!(kernel_main, config = &BOOTLOADER_CONFIG);

fn kernel_main(boot_info: &'static mut BootInfo) -> ! {
    // ── Phase 1: Serial (AI communication channel) ──
    serial::init();
    serial::puts("[agenticOS] Serial on COM1 @ 115200\n");

    // ── Phase 2: CPU tables ──
    gdt::init();
    serial::puts("[agenticOS] GDT + TSS loaded\n");

    interrupts::init();
    serial::puts("[agenticOS] IDT loaded, PIC initialized\n");

    // ── Phase 3: Memory ──
    let phys_mem_offset = boot_info
        .physical_memory_offset
        .into_option()
        .expect("physical memory mapping required");

    memory::init(phys_mem_offset, &boot_info.memory_regions);
    serial::puts("[agenticOS] Frame allocator + heap ready\n");

    // ── Phase 4: Keyboard ──
    keyboard::init();
    serial::puts("[agenticOS] PS/2 keyboard ready\n");

    // ── Phase 5: Framebuffer ──
    if let Some(fb_info) = boot_info.framebuffer.as_mut() {
        framebuffer::init(fb_info);
        framebuffer::clear(0x00, 0x10, 0x30); // dark navy background

        framebuffer::puts("========================================\n");
        framebuffer::puts("  agenticOS v0.1\n");
        framebuffer::puts("  AI-First Operating System\n");
        framebuffer::puts("========================================\n\n");
        framebuffer::puts("[BOOT] Kernel loaded\n");
        framebuffer::puts("[BOOT] Serial: COM1 (AI channel)\n");
        framebuffer::puts("[BOOT] Memory: heap initialized\n");
        framebuffer::puts("[BOOT] Interrupts: active\n");
        framebuffer::puts("[BOOT] Keyboard: PS/2 ready\n\n");
        framebuffer::puts("Waiting for AI agent on serial...\n");
        framebuffer::puts("> ");
    }

    serial::puts("[agenticOS] Framebuffer initialized\n");

    // ── Phase 6: Filesystem ──
    fs::init();
    serial::puts("[agenticOS] Filesystem (ramfs) ready\n");

    // ── Phase 6b: Networking ──
    pci::enumerate();
    net::init();
    serial::puts("[agenticOS] Network stack ready\n");

    // ── Phase 6c: AI subsystem ──
    ai::init();
    serial::puts("[agenticOS] AI subsystem ready\n");

    // ── Phase 7: Agent protocol ──
    agent::init();
    serial::puts("[agenticOS] Agent protocol server ready\n");

    // ── Phase 8: Enable interrupts & enter main loop ──
    x86_64::instructions::interrupts::enable();
    serial::puts("[agenticOS] Interrupts enabled\n");
    serial::puts("\n");
    serial::puts("=========================================\n");
    serial::puts(" agenticOS v0.1 — BOOT COMPLETE\n");
    serial::puts(" AI-First Operating System\n");
    serial::puts(" Agent protocol ready on COM1\n");
    serial::puts("=========================================\n");
    serial::puts("\n");

    // Main loop: halt until next interrupt, poll agent protocol & network
    loop {
        agent::poll();
        net::poll();

        // Check if the agent loop has a pending goal to execute
        if let Some(goal) = agent::agentic::take_pending_goal() {
            agent::agentic::run_agent(goal);
        }

        x86_64::instructions::hlt();
    }
}
