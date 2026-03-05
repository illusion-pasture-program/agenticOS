#!/usr/bin/env python3
"""
agenticOS Demo — Send JSON-RPC commands to the kernel over QEMU serial.

This script boots agenticOS in QEMU and communicates with it via a named pipe
(Windows) or pty (Unix) for bidirectional serial I/O.
"""

import subprocess
import os
import sys
import time
import json
import socket
import threading

PROJECT_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
QEMU = r"C:\Program Files\qemu\qemu-system-x86_64.exe"
BIOS_IMG = os.path.join(PROJECT_DIR, "target", "agentOS-bios.img")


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
    print("==> Build OK\n")


def rpc_call(sock, method, params=None, id=1):
    """Send a JSON-RPC request over socket and read the response."""
    msg = {"jsonrpc": "2.0", "method": method, "id": id}
    if params:
        msg["params"] = params
    payload = json.dumps(msg) + "\n"
    sock.sendall(payload.encode())

    # Read response (line-delimited)
    buf = b""
    while True:
        chunk = sock.recv(4096)
        if not chunk:
            break
        buf += chunk
        if b"\n" in buf:
            break

    # Find the JSON response line (skip boot output)
    lines = buf.decode(errors="replace").split("\n")
    for line in lines:
        line = line.strip()
        if line.startswith("{"):
            try:
                return json.loads(line)
            except json.JSONDecodeError:
                continue
    return None


def drain_boot_output(sock, timeout=4):
    """Read and discard boot output until the kernel is ready."""
    sock.settimeout(0.5)
    end_time = time.time() + timeout
    boot_text = ""
    while time.time() < end_time:
        try:
            data = sock.recv(4096).decode(errors="replace")
            boot_text += data
            if "BOOT COMPLETE" in data:
                time.sleep(0.5)  # let it finish
                # Drain any remaining
                try:
                    while True:
                        sock.recv(4096)
                except socket.timeout:
                    pass
                break
        except socket.timeout:
            continue
    sock.settimeout(5.0)
    return boot_text


def run_demo():
    """Boot QEMU with TCP serial, send JSON-RPC commands."""

    # Kill any lingering QEMU
    subprocess.run(["taskkill", "/F", "/IM", "qemu-system-x86_64.exe"],
                   capture_output=True)
    time.sleep(0.5)

    # Find a free port
    port = 4444

    print(f"==> Starting QEMU with serial on TCP port {port}...")
    proc = subprocess.Popen([
        QEMU,
        "-machine", "q35",
        "-drive", f"format=raw,file={BIOS_IMG}",
        "-serial", f"tcp:127.0.0.1:{port},server=on,wait=off",
        "-m", "256M",
        "-display", "none",
        "-no-reboot",
        "-no-shutdown",
        "-device", "virtio-net-pci,netdev=net0",
        "-netdev", "user,id=net0",
    ])

    time.sleep(2)  # Let QEMU start

    try:
        # Connect to serial
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        sock.connect(("127.0.0.1", port))
        print("==> Connected to serial port\n")

        # Wait for boot to complete
        print("==> Waiting for boot...")
        boot = drain_boot_output(sock, timeout=6)
        print("==> Boot complete!\n")

        # ── Demo: Send JSON-RPC commands ──

        print("=" * 60)
        print("  agenticOS Agent Protocol Demo")
        print("=" * 60)
        print()

        # 1. system.info
        print(">>> system.info")
        resp = rpc_call(sock, "system.info", id=1)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 2. system.capabilities
        print(">>> system.capabilities")
        resp = rpc_call(sock, "system.capabilities", id=2)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 3. memory.stats
        print(">>> memory.stats")
        resp = rpc_call(sock, "memory.stats", id=3)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 4. Create a directory
        print(">>> fs.mkdir /home")
        resp = rpc_call(sock, "fs.mkdir", {"path": "/home"}, id=4)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 5. Write a file
        print('>>> fs.write /home/hello.txt "Hello from the AI agent!"')
        resp = rpc_call(sock, "fs.write", {"path": "/home/hello.txt", "data": "Hello from the AI agent!"}, id=5)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 6. Read the file back
        print(">>> fs.read /home/hello.txt")
        resp = rpc_call(sock, "fs.read", {"path": "/home/hello.txt"}, id=6)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 7. List root directory
        print(">>> fs.list /")
        resp = rpc_call(sock, "fs.list", {"path": "/"}, id=7)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 8. Write to the framebuffer display
        print('>>> display.write "\\nAI agent was here!\\n"')
        resp = rpc_call(sock, "display.write", {"text": "\nAI agent was here!\n"}, id=8)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 9. Network info
        print(">>> net.info")
        resp = rpc_call(sock, "net.info", id=9)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 10. List all capabilities (should show 18 tools now)
        print(">>> system.capabilities")
        resp = rpc_call(sock, "system.capabilities", id=10)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        # 11. Test an invalid method
        print(">>> nonexistent.method")
        resp = rpc_call(sock, "nonexistent.method", id=11)
        print(f"<<< {json.dumps(resp, indent=2)}\n")

        print("=" * 60)
        print("  Demo complete — agenticOS responds to AI commands!")
        print("=" * 60)

        sock.close()

    except Exception as e:
        print(f"ERROR: {e}")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    build()
    run_demo()
