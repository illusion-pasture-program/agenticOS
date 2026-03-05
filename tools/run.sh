#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$PROJECT_DIR"

echo "=== agenticOS Build & Run ==="
echo ""

# Build boot images (this also builds the kernel)
echo "[1/2] Building kernel + boot images..."
cargo run -p boot --release

BIOS_IMG="target/agentOS-bios.img"
UEFI_IMG="target/agentOS-uefi.img"

# Prefer BIOS boot (simpler, no OVMF needed)
if [ -f "$BIOS_IMG" ]; then
    echo ""
    echo "[2/2] Launching QEMU (BIOS mode)..."
    echo "      Serial output on stdio. Press Ctrl+A, X to exit QEMU."
    echo ""
    qemu-system-x86_64 \
        -drive format=raw,file="$BIOS_IMG" \
        -serial stdio \
        -m 256M \
        -display sdl \
        -no-reboot \
        -no-shutdown
else
    echo "ERROR: Boot image not found at $BIOS_IMG"
    exit 1
fi
