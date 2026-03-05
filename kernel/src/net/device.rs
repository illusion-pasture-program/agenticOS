// net/device.rs — smoltcp Device implementation wrapping VirtIO-net
//
// Bridges virtio-drivers' VirtIONetRaw with smoltcp's Device trait,
// providing packet send/receive through the VirtIO virtqueue mechanism.

use alloc::vec;
use alloc::vec::Vec;
use smoltcp::phy::{self, Device, DeviceCapabilities, Medium};
use smoltcp::time::Instant;
use virtio_drivers::device::net::VirtIONetRaw;
use virtio_drivers::transport::pci::PciTransport;

use super::virtio_hal::OsHal;

/// Queue size for virtio-net virtqueues.
pub const QUEUE_SIZE: usize = 16;

/// Maximum Transmission Unit (standard Ethernet).
const MTU: usize = 1514;

/// Wrapper around VirtIONetRaw that implements smoltcp's Device trait.
pub struct VirtioNetDevice {
    inner: VirtIONetRaw<OsHal, PciTransport, QUEUE_SIZE>,
    /// Temporary receive buffer — reused across receive calls.
    rx_buf: Vec<u8>,
}

impl VirtioNetDevice {
    /// Create a new VirtIO network device wrapper.
    pub fn new(inner: VirtIONetRaw<OsHal, PciTransport, QUEUE_SIZE>) -> Self {
        Self {
            inner,
            rx_buf: vec![0u8; MTU + 100], // extra space for virtio header
        }
    }

    /// Return the MAC address of the device.
    pub fn mac_address(&self) -> [u8; 6] {
        self.inner.mac_address()
    }
}

// ── smoltcp Device trait ──

impl Device for VirtioNetDevice {
    type RxToken<'a> = VirtioRxToken where Self: 'a;
    type TxToken<'a> = VirtioTxToken<'a> where Self: 'a;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        // Check if there's a pending receive
        if self.inner.poll_receive().is_none() {
            return None;
        }

        // Try to receive a packet
        match self.inner.receive_wait(&mut self.rx_buf) {
            Ok((_hdr_len, pkt_len)) => {
                // The packet data starts after the virtio net header.
                // receive_wait returns (header_length, packet_length).
                // We need to give smoltcp just the ethernet frame.
                let total_len = _hdr_len + pkt_len;
                if total_len > self.rx_buf.len() {
                    return None;
                }

                // Copy the packet data out (the ethernet frame portion)
                let packet = self.rx_buf[_hdr_len.._hdr_len + pkt_len].to_vec();

                Some((
                    VirtioRxToken { packet },
                    VirtioTxToken { device: &mut self.inner },
                ))
            }
            Err(_) => None,
        }
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        if self.inner.can_send() {
            Some(VirtioTxToken { device: &mut self.inner })
        } else {
            None
        }
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = MTU;
        caps.max_burst_size = Some(1);
        caps
    }
}

// ── RxToken ──

pub struct VirtioRxToken {
    packet: Vec<u8>,
}

impl phy::RxToken for VirtioRxToken {
    fn consume<R, F>(mut self, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        f(&mut self.packet)
    }
}

// ── TxToken ──

pub struct VirtioTxToken<'a> {
    device: &'a mut VirtIONetRaw<OsHal, PciTransport, QUEUE_SIZE>,
}

impl<'a> phy::TxToken for VirtioTxToken<'a> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = vec![0u8; len];
        let result = f(&mut buf);
        // Send the packet via virtio. If this fails, we log but still
        // return the result (smoltcp doesn't have a way to report tx errors
        // through the token interface).
        if let Err(_e) = self.device.send(&buf) {
            crate::serial::puts("[net] virtio send error\n");
        }
        result
    }
}
