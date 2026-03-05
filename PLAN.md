# agenticOS — AI-First Operating System

## Philosophy

An OS designed **for AI to operate**, not humans. Every subsystem exposes structured,
typed APIs. The OS is a programmable substrate that an AI agent (Claude) can fully
introspect, control, and modify through a tool protocol — MCP built into the kernel.

## SPEED STRATEGY

Use battle-tested `no_std` Rust crates for the boring parts, write the interesting
AI-first parts ourselves. Still from first principles — we write every line of kernel
code — but we stand on the shoulders of the Rust OS ecosystem.

**Key accelerators:**
- `bootloader` v0.11 — handles UEFI/BIOS boot, gives us framebuffer + memory map
- `x86_64` — GDT, IDT, page tables, port I/O
- `uart_16550` — serial port driver
- `pc-keyboard` — PS/2 keyboard decoding
- `pic8259` — interrupt controller
- `linked_list_allocator` — heap allocator
- `smoltcp` — full TCP/IP stack (no_std!)
- `virtio-drivers` — QEMU virtual NIC/block devices
- `serde` + `serde-json-core` — JSON parsing (no_std)
- `spin` — spinlock primitives

## Architecture

```
┌──────────────────────────────────────────────────────┐
│          AI Agent (Claude via serial/network)         │
└───────────────────────┬──────────────────────────────┘
                        │ JSON-RPC over Serial / TCP
                        ▼
┌──────────────────────────────────────────────────────┐
│             Agent Protocol Server                     │
│  Tool Registry │ State Inspector │ Event Stream       │
├──────────────────────────────────────────────────────┤
│             System Services                           │
│  ┌──────────┐ ┌────────────┐ ┌─────────────────────┐ │
│  │ Process  │ │ Filesystem │ │ Network Stack       │ │
│  │ Manager  │ │ (ramfs)    │ │ (smoltcp+virtio)    │ │
│  └──────────┘ └────────────┘ └─────────────────────┘ │
├──────────────────────────────────────────────────────┤
│             Kernel Core                               │
│  Frame Alloc │ Page Tables │ Heap │ Interrupts │ GDT  │
├──────────────────────────────────────────────────────┤
│             Hardware Abstraction                      │
│  Framebuffer │ Serial (UART) │ PS/2 │ PCI │ virtio   │
├──────────────────────────────────────────────────────┤
│             bootloader crate (v0.11)                  │
│  UEFI/BIOS boot → memory map → framebuffer → kernel  │
└──────────────────────────────────────────────────────┘
```

## Project Structure

```
agenticOS/
├── Cargo.toml               # Workspace root
├── rust-toolchain.toml      # Pin nightly + components
├── kernel/                  # The OS kernel (THE MAIN EVENT)
│   ├── Cargo.toml
│   ├── src/
│   │   ├── main.rs          # Entry point, init sequence
│   │   ├── serial.rs        # Serial port I/O (AI comm channel)
│   │   ├── framebuffer.rs   # Framebuffer text console
│   │   ├── gdt.rs           # Global Descriptor Table + TSS
│   │   ├── interrupts.rs    # IDT, handlers, PIC
│   │   ├── memory.rs        # Frame allocator + page tables + heap
│   │   ├── keyboard.rs      # PS/2 keyboard handler
│   │   ├── pci.rs           # PCI bus scan
│   │   ├── virtio_net.rs    # virtio network device driver
│   │   ├── net.rs           # smoltcp integration (TCP/IP)
│   │   ├── fs.rs            # In-memory filesystem
│   │   ├── scheduler.rs     # Cooperative task scheduler
│   │   ├── agent/
│   │   │   ├── mod.rs       # Agent protocol server
│   │   │   ├── protocol.rs  # JSON-RPC types + parser
│   │   │   ├── registry.rs  # Tool registry
│   │   │   └── tools.rs     # All built-in OS tools
│   │   └── panic.rs         # Panic handler
│   └── build.rs             # Build script (if needed)
├── boot/                    # Boot image builder
│   ├── Cargo.toml           # depends on `bootloader` + kernel
│   └── src/
│       └── main.rs          # Creates bootable disk image
├── tools/
│   ├── run.sh               # Build + QEMU launch script
│   └── test-agent.py        # Test agent protocol over serial
└── PLAN.md
```

## Implementation — SWARMED IN 3 WAVES

### Wave 1: BOOTABLE KERNEL (Parallel agent swarm)
**Target: Boots in QEMU, shows banner, serial works**

Files to create simultaneously (independent):
- `Cargo.toml` — workspace config
- `rust-toolchain.toml` — nightly + rust-src
- `kernel/Cargo.toml` — kernel deps
- `kernel/src/main.rs` — entry point + init
- `kernel/src/serial.rs` — UART serial driver
- `kernel/src/framebuffer.rs` — text rendering to framebuffer
- `kernel/src/gdt.rs` — GDT + TSS setup
- `kernel/src/interrupts.rs` — IDT + exception handlers + PIC
- `kernel/src/memory.rs` — frame allocator + heap
- `kernel/src/panic.rs` — panic handler (prints to serial + framebuffer)
- `boot/Cargo.toml` — boot image builder
- `boot/src/main.rs` — builds disk image from kernel ELF
- `tools/run.sh` — build + QEMU launch

### Wave 2: AGENT PROTOCOL + KEYBOARD + FS
**Target: AI can connect via serial and operate the OS**

- `kernel/src/keyboard.rs` — PS/2 keyboard with scancode queue
- `kernel/src/fs.rs` — ramfs (in-memory filesystem)
- `kernel/src/agent/mod.rs` — protocol server main loop
- `kernel/src/agent/protocol.rs` — JSON-RPC message types
- `kernel/src/agent/registry.rs` — tool registration
- `kernel/src/agent/tools.rs` — system/memory/display/fs/keyboard tools

### Wave 3: NETWORKING
**Target: OS has TCP/IP, can reach the internet**

- `kernel/src/pci.rs` — PCI bus enumeration
- `kernel/src/virtio_net.rs` — virtio-net device driver
- `kernel/src/net.rs` — smoltcp TCP/IP integration
- Extend agent tools with network operations
- Add Claude API client tool

## Key Dependencies

```toml
# kernel/Cargo.toml
[dependencies]
bootloader_api = "0.11"
x86_64 = "0.15"
uart_16550 = "0.3"
pic8259 = "0.11"
pc-keyboard = "0.7"
spin = "0.9"
linked_list_allocator = "0.10"
serde = { version = "1", default-features = false, features = ["derive"] }
serde-json-core = "0.6"
smoltcp = { version = "0.11", default-features = false, features = ["medium-ethernet", "proto-ipv4", "socket-tcp", "socket-udp"] }
log = "0.4"

# boot/Cargo.toml
[dependencies]
bootloader = "0.11"
```

## Build & Run

```bash
# One-time setup
rustup toolchain install nightly --component rust-src llvm-tools
cargo install bootimage  # or we use the boot/ crate

# Build kernel → create disk image → launch QEMU
cd boot && cargo run -- --release
# OR
./tools/run.sh
```

## QEMU Launch Command

```bash
qemu-system-x86_64 \
  -drive format=raw,file=target/boot-uefi.img \
  -bios /path/to/OVMF.fd \
  -serial stdio \
  -m 256M \
  -device virtio-net-pci,netdev=net0 \
  -netdev user,id=net0 \
  -display sdl
```

## Agent Protocol (JSON-RPC 2.0 over serial)

```
→ {"jsonrpc":"2.0","method":"system.capabilities","id":1}
← {"jsonrpc":"2.0","result":{"tools":["system.info","memory.stats","display.write","fs.list",...]},"id":1}

→ {"jsonrpc":"2.0","method":"memory.stats","id":2}
← {"jsonrpc":"2.0","result":{"total_mb":256,"used_mb":12,"free_mb":244},"id":2}

→ {"jsonrpc":"2.0","method":"fs.write","params":{"path":"/hello.txt","data":"Hello from AI!"},"id":3}
← {"jsonrpc":"2.0","result":{"ok":true,"bytes_written":14},"id":3}

→ {"jsonrpc":"2.0","method":"display.write","params":{"text":"AI was here!\n"},"id":4}
← {"jsonrpc":"2.0","result":{"ok":true},"id":4}
```

## Tool Categories
| Category   | Tools                                            |
|------------|--------------------------------------------------|
| system     | info, capabilities, uptime, shutdown, reboot     |
| memory     | stats, read, write, alloc, free                  |
| display    | write, clear, set_color                          |
| keyboard   | poll, read_line                                  |
| fs         | list, read, write, delete, mkdir, stat           |
| process    | list, spawn, kill, info                          |
| device     | list, info                                       |
| net        | interfaces, connect, listen, send, recv          |
| events     | subscribe, poll                                  |
| ai         | query (calls Claude API over network)            |
