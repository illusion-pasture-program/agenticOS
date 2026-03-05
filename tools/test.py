#!/usr/bin/env python3
"""Build agenticOS and boot in QEMU, capturing serial output."""

import subprocess
import os
import sys
import time

PROJECT_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
QEMU = r"C:\Program Files\qemu\qemu-system-x86_64.exe"
BIOS_IMG = os.path.join(PROJECT_DIR, "target", "agentOS-bios.img")
SERIAL_OUT = os.path.join(PROJECT_DIR, "target", "serial-output.txt")
BOOT_WAIT = int(sys.argv[1]) if len(sys.argv) > 1 else 5  # seconds to wait


def kill_qemu():
    """Kill any running QEMU processes."""
    subprocess.run(
        ["taskkill", "/F", "/IM", "qemu-system-x86_64.exe"],
        capture_output=True
    )
    time.sleep(0.5)


def build():
    print("==> Building kernel + boot images...")
    result = subprocess.run(
        ["cargo", "run", "-p", "boot", "--release"],
        cwd=PROJECT_DIR,
        capture_output=True, text=True
    )
    if result.returncode != 0:
        print("BUILD FAILED:")
        print(result.stderr)
        sys.exit(1)
    print("==> Build OK")


def boot_and_capture():
    # Kill any lingering QEMU first
    kill_qemu()

    # Remove old serial output
    try:
        if os.path.exists(SERIAL_OUT):
            os.remove(SERIAL_OUT)
    except PermissionError:
        kill_qemu()
        time.sleep(1)
        os.remove(SERIAL_OUT)

    print(f"==> Booting in QEMU (capturing serial for {BOOT_WAIT}s)...")
    proc = subprocess.Popen([
        QEMU,
        "-machine", "q35",
        "-drive", f"format=raw,file={BIOS_IMG}",
        "-serial", f"file:{SERIAL_OUT}",
        "-m", "256M",
        "-display", "none",
        "-no-reboot",
        "-no-shutdown",
        "-device", "virtio-net-pci,netdev=net0",
        "-netdev", "user,id=net0",
    ])

    time.sleep(BOOT_WAIT)
    proc.terminate()
    try:
        proc.wait(timeout=3)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()

    print("==> QEMU terminated. Serial output:\n")
    if os.path.exists(SERIAL_OUT):
        with open(SERIAL_OUT, "r") as f:
            content = f.read()
            lines = content.split("\n")
            for line in lines:
                if line.startswith("INFO"):
                    continue
                print(line)
    else:
        print("(no serial output captured)")


if __name__ == "__main__":
    build()
    boot_and_capture()
