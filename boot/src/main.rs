use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Step 1: Build the kernel
    println!("==> Building kernel for x86_64-unknown-none...");
    let status = Command::new("cargo")
        .args([
            "build",
            "-p",
            "kernel",
            "--target",
            "x86_64-unknown-none",
            "--release",
        ])
        .status()
        .expect("failed to run cargo build");

    if !status.success() {
        eprintln!("Kernel build FAILED");
        std::process::exit(1);
    }
    println!("==> Kernel built successfully.");

    // Step 2: Locate the kernel binary
    let kernel_path = PathBuf::from("target/x86_64-unknown-none/release/kernel");
    if !kernel_path.exists() {
        eprintln!(
            "Kernel binary not found at {}",
            kernel_path.display()
        );
        std::process::exit(1);
    }

    // Step 3: Create boot images
    let out_dir = PathBuf::from("target");

    // UEFI image
    let uefi_path = out_dir.join("agentOS-uefi.img");
    println!("==> Creating UEFI boot image...");
    bootloader::UefiBoot::new(&kernel_path)
        .create_disk_image(&uefi_path)
        .expect("failed to create UEFI disk image");
    println!("    {}", uefi_path.display());

    // BIOS image
    let bios_path = out_dir.join("agentOS-bios.img");
    println!("==> Creating BIOS boot image...");
    bootloader::BiosBoot::new(&kernel_path)
        .create_disk_image(&bios_path)
        .expect("failed to create BIOS disk image");
    println!("    {}", bios_path.display());

    println!("\n==> Boot images ready!");
    println!("    UEFI: {}", uefi_path.display());
    println!("    BIOS: {}", bios_path.display());
    println!("\nRun with QEMU:");
    println!("  BIOS: qemu-system-x86_64 -drive format=raw,file={} -serial stdio", bios_path.display());
    println!("  UEFI: qemu-system-x86_64 -bios OVMF.fd -drive format=raw,file={} -serial stdio", uefi_path.display());
}
