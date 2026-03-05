// pci.rs — PCI bus enumeration using x86 port I/O
//
// Uses config address port 0xCF8 and config data port 0xCFC to scan
// PCI bus 0 for all devices and functions. This is the "Configuration
// Mechanism #1" defined by the PCI Local Bus Specification.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use x86_64::instructions::port::Port;

/// PCI Configuration Address Port (write-only for address selection).
const PCI_CONFIG_ADDR: u16 = 0xCF8;
/// PCI Configuration Data Port (read/write for config space data).
const PCI_CONFIG_DATA: u16 = 0xCFC;

/// A discovered PCI device.
#[derive(Debug, Clone)]
pub struct PciDevice {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class_code: u8,
    pub subclass: u8,
    pub header_type: u8,
    pub bars: [u32; 6],
}

impl PciDevice {
    /// Return a human-readable description for logging.
    pub fn description(&self) -> String {
        format!(
            "{:02x}:{:02x}.{} vendor={:04x} device={:04x} class={:02x}:{:02x}",
            self.bus, self.device, self.function,
            self.vendor_id, self.device_id,
            self.class_code, self.subclass,
        )
    }

    /// Check if this device is a VirtIO network device.
    /// VirtIO vendor ID is 0x1AF4.
    /// Legacy net device ID: 0x1000, Modern (transitional): 0x1041.
    pub fn is_virtio_net(&self) -> bool {
        self.vendor_id == 0x1AF4
            && (self.device_id == 0x1000 || self.device_id == 0x1041)
    }
}

/// Read a 32-bit value from PCI configuration space.
///
/// The address is formed as:
///   bit 31    = enable
///   bits 23:16 = bus
///   bits 15:11 = device
///   bits 10:8  = function
///   bits 7:0   = offset (must be 4-byte aligned)
pub fn pci_config_read_u32(bus: u8, device: u8, function: u8, offset: u8) -> u32 {
    let address: u32 = (1u32 << 31)                        // enable bit
        | ((bus as u32) << 16)
        | ((device as u32 & 0x1F) << 11)
        | ((function as u32 & 0x07) << 8)
        | ((offset as u32) & 0xFC);                       // 4-byte aligned

    unsafe {
        let mut addr_port = Port::<u32>::new(PCI_CONFIG_ADDR);
        let mut data_port = Port::<u32>::new(PCI_CONFIG_DATA);
        addr_port.write(address);
        data_port.read()
    }
}

/// Write a 32-bit value to PCI configuration space.
pub fn pci_config_write_u32(bus: u8, device: u8, function: u8, offset: u8, value: u32) {
    let address: u32 = (1u32 << 31)
        | ((bus as u32) << 16)
        | ((device as u32 & 0x1F) << 11)
        | ((function as u32 & 0x07) << 8)
        | ((offset as u32) & 0xFC);

    unsafe {
        let mut addr_port = Port::<u32>::new(PCI_CONFIG_ADDR);
        let mut data_port = Port::<u32>::new(PCI_CONFIG_DATA);
        addr_port.write(address);
        data_port.write(value);
    }
}

/// Read a 16-bit value from PCI configuration space.
pub fn pci_config_read_u16(bus: u8, device: u8, function: u8, offset: u8) -> u16 {
    let val = pci_config_read_u32(bus, device, function, offset & 0xFC);
    // Select the correct 16-bit half based on the offset.
    ((val >> ((offset & 2) * 8)) & 0xFFFF) as u16
}

/// Read the 6 BARs (Base Address Registers) for a PCI device.
fn read_bars(bus: u8, device: u8, function: u8) -> [u32; 6] {
    let mut bars = [0u32; 6];
    for i in 0..6 {
        bars[i] = pci_config_read_u32(bus, device, function, 0x10 + (i as u8) * 4);
    }
    bars
}

/// Scan PCI bus 0 and return a list of all discovered devices.
///
/// Scans all 32 device slots, and for each device that exists, scans all
/// 8 possible functions. A device/function is considered absent if its
/// vendor ID is 0xFFFF.
pub fn enumerate() -> Vec<PciDevice> {
    let mut devices = Vec::new();

    crate::serial::puts("[pci] Scanning bus 0...\n");

    for device_slot in 0u8..32 {
        // Check function 0 first
        let vendor_device = pci_config_read_u32(0, device_slot, 0, 0);
        let vendor_id = (vendor_device & 0xFFFF) as u16;
        if vendor_id == 0xFFFF {
            continue; // No device in this slot
        }

        // Check if multi-function device
        let header_type_reg = pci_config_read_u32(0, device_slot, 0, 0x0C);
        let header_type = ((header_type_reg >> 16) & 0xFF) as u8;
        let is_multi_function = (header_type & 0x80) != 0;

        let max_function = if is_multi_function { 8 } else { 1 };

        for function in 0u8..max_function {
            let vendor_device = pci_config_read_u32(0, device_slot, function, 0);
            let vendor_id = (vendor_device & 0xFFFF) as u16;
            if vendor_id == 0xFFFF {
                continue;
            }

            let device_id = ((vendor_device >> 16) & 0xFFFF) as u16;

            // Read class code and subclass (offset 0x08)
            let class_reg = pci_config_read_u32(0, device_slot, function, 0x08);
            let class_code = ((class_reg >> 24) & 0xFF) as u8;
            let subclass = ((class_reg >> 16) & 0xFF) as u8;

            // Read header type for this function
            let ht_reg = pci_config_read_u32(0, device_slot, function, 0x0C);
            let ht = ((ht_reg >> 16) & 0x7F) as u8; // mask off multi-function bit

            // Read BARs (only for type 0 headers)
            let bars = if ht == 0 {
                read_bars(0, device_slot, function)
            } else {
                [0u32; 6]
            };

            let dev = PciDevice {
                bus: 0,
                device: device_slot,
                function,
                vendor_id,
                device_id,
                class_code,
                subclass,
                header_type: ht,
                bars,
            };

            // Log the device
            crate::serial::puts("[pci]   ");
            crate::serial::puts(&dev.description());
            crate::serial::puts("\n");

            devices.push(dev);
        }
    }

    crate::serial::puts("[pci] Found ");
    log_usize(devices.len());
    crate::serial::puts(" device(s)\n");

    devices
}

/// Find the first VirtIO network device on the PCI bus.
pub fn find_virtio_net() -> Option<PciDevice> {
    let devices = enumerate();
    devices.into_iter().find(|d| d.is_virtio_net())
}

/// Enable bus mastering for a PCI device (required for DMA).
pub fn enable_bus_mastering(bus: u8, device: u8, function: u8) {
    let cmd_status = pci_config_read_u32(bus, device, function, 0x04);
    // Set bit 2 (Bus Master Enable) in the Command register (lower 16 bits)
    let new_cmd = cmd_status | (1 << 2);
    pci_config_write_u32(bus, device, function, 0x04, new_cmd);
}

/// Simple decimal number printer for serial output.
fn log_usize(val: usize) {
    if val == 0 {
        crate::serial::puts("0");
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = 0;
    let mut v = val;
    while v > 0 {
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        i += 1;
    }
    // Reverse and print
    for j in (0..i).rev() {
        crate::serial::put_byte(buf[j]);
    }
}
