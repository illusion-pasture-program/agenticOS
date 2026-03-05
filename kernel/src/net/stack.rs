// net/stack.rs — smoltcp TCP/IP stack for agenticOS
//
// Manages the network interface, socket set, and provides high-level
// TCP and HTTP operations. Uses static IP configuration suitable for
// QEMU user-mode networking (10.0.2.x subnet).

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use spin::Mutex;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::socket::tcp;
use smoltcp::socket::udp;
use smoltcp::time::Instant;
use smoltcp::wire::{
    EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address,
};

use virtio_drivers::device::net::VirtIONetRaw;
use virtio_drivers::transport::pci::bus::{Cam, DeviceFunction, PciRoot};
use virtio_drivers::transport::pci::PciTransport;

use super::device::{VirtioNetDevice, QUEUE_SIZE};
use super::virtio_hal::OsHal;

// ── Static IP Configuration (QEMU user-mode networking defaults) ──

const IP_ADDR: [u8; 4] = [10, 0, 2, 15];
const IP_PREFIX: u8 = 24;
const GATEWAY: [u8; 4] = [10, 0, 2, 2];
const DNS: [u8; 4] = [10, 0, 2, 3];

// ── Global State ──

/// Whether the network stack has been successfully initialized.
static NET_AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Monotonic timestamp counter (milliseconds). Incremented on each poll().
static TIMESTAMP_MS: AtomicU64 = AtomicU64::new(0);

/// Next ephemeral port for TCP connections.
static NEXT_PORT: AtomicU64 = AtomicU64::new(49152);

/// The global network stack state.
static NET_STACK: Mutex<Option<NetworkStack>> = Mutex::new(None);

/// Network info returned by `net_info()`.
pub struct NetworkInfo {
    pub mac: [u8; 6],
    pub ip: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub status: &'static str,
}

/// Holds all smoltcp state.
struct NetworkStack {
    iface: Interface,
    device: VirtioNetDevice,
    sockets: SocketSet<'static>,
    /// Map from our handle index to smoltcp SocketHandle.
    handles: BTreeMap<usize, SocketHandle>,
    /// Next handle index to assign.
    next_handle: usize,
    /// MAC address of the NIC.
    mac: [u8; 6],
}

// ── ECAM / PCI MMIO Base Addresses ──
// QEMU Q35 machine type: ECAM at 0xB000_0000
// QEMU i440FX: No ECAM, but we try both.
// We also support the common QEMU MMIO PCI config range.

const ECAM_BASE_Q35: u64 = 0xB000_0000;
const ECAM_BASE_PIIX: u64 = 0xE000_0000; // Some QEMU versions

/// Initialize the network stack.
///
/// Discovers the VirtIO-net device on the PCI bus (using our port I/O
/// enumeration), then sets up the virtio-drivers PCI transport and
/// smoltcp interface.
///
/// If no VirtIO-net device is found, logs a warning and returns
/// without crashing.
pub fn init() {
    crate::serial::puts("[net] Initializing network stack...\n");

    // Step 1: Find the VirtIO-net device via our port I/O PCI scan.
    let pci_dev = match crate::pci::find_virtio_net() {
        Some(dev) => {
            crate::serial::puts("[net] Found VirtIO-net: ");
            crate::serial::puts(&dev.description());
            crate::serial::puts("\n");
            dev
        }
        None => {
            crate::serial::puts("[net] WARNING: No VirtIO-net device found. Networking unavailable.\n");
            return;
        }
    };

    // Enable bus mastering for the device (required for DMA).
    crate::pci::enable_bus_mastering(pci_dev.bus, pci_dev.device, pci_dev.function);
    crate::serial::puts("[net] Bus mastering enabled\n");

    // Step 2: Create the virtio-drivers PCI transport.
    // We need a PciRoot pointing to the PCI ECAM/MMIO config space.
    // The bootloader has mapped all physical memory, so we can access it
    // via the physical memory offset.
    let transport = {
        let ecam_virt = crate::memory::phys_to_virt(ECAM_BASE_Q35);
        let mut pci_root = unsafe {
            PciRoot::new(ecam_virt as *mut u8, Cam::Ecam)
        };

        let dev_fn = DeviceFunction {
            bus: pci_dev.bus,
            device: pci_dev.device,
            function: pci_dev.function,
        };

        match PciTransport::new::<OsHal>(&mut pci_root, dev_fn) {
            Ok(t) => {
                crate::serial::puts("[net] PCI transport created (Q35 ECAM)\n");
                t
            }
            Err(_e) => {
                // Try the i440FX ECAM base
                crate::serial::puts("[net] Q35 ECAM failed, trying alternate base...\n");
                let ecam_virt2 = crate::memory::phys_to_virt(ECAM_BASE_PIIX);
                let mut pci_root2 = unsafe {
                    PciRoot::new(ecam_virt2 as *mut u8, Cam::Ecam)
                };
                match PciTransport::new::<OsHal>(&mut pci_root2, dev_fn) {
                    Ok(t) => {
                        crate::serial::puts("[net] PCI transport created (alternate ECAM)\n");
                        t
                    }
                    Err(_e2) => {
                        // Try with MmioCam (256-byte config space per function)
                        crate::serial::puts("[net] Alternate ECAM failed, trying MmioCam...\n");
                        let mmio_virt = crate::memory::phys_to_virt(ECAM_BASE_Q35);
                        let mut pci_root3 = unsafe {
                            PciRoot::new(mmio_virt as *mut u8, Cam::MmioCam)
                        };
                        match PciTransport::new::<OsHal>(&mut pci_root3, dev_fn) {
                            Ok(t) => {
                                crate::serial::puts("[net] PCI transport created (MmioCam)\n");
                                t
                            }
                            Err(_e3) => {
                                crate::serial::puts("[net] ERROR: Failed to create PCI transport. Networking unavailable.\n");
                                return;
                            }
                        }
                    }
                }
            }
        }
    };

    // Step 3: Create the VirtIO-net raw driver.
    let virtio_net = match VirtIONetRaw::<OsHal, PciTransport, QUEUE_SIZE>::new(transport) {
        Ok(net) => {
            crate::serial::puts("[net] VirtIO-net driver initialized\n");
            net
        }
        Err(_e) => {
            crate::serial::puts("[net] ERROR: Failed to initialize VirtIO-net driver\n");
            return;
        }
    };

    let mac = virtio_net.mac_address();
    crate::serial::puts("[net] MAC: ");
    log_mac(&mac);
    crate::serial::puts("\n");

    // Step 4: Wrap in smoltcp Device.
    let mut device = VirtioNetDevice::new(virtio_net);

    // Step 5: Create smoltcp Interface with static IP config.
    let hw_addr = HardwareAddress::Ethernet(EthernetAddress(mac));
    let config = Config::new(hw_addr);
    let now = Instant::from_millis(0);

    let mut iface = Interface::new(config, &mut device, now);

    // Set IP address
    iface.update_ip_addrs(|addrs| {
        addrs.push(IpCidr::new(
            IpAddress::v4(IP_ADDR[0], IP_ADDR[1], IP_ADDR[2], IP_ADDR[3]),
            IP_PREFIX,
        )).ok();
    });

    // Set default gateway
    iface.routes_mut()
        .add_default_ipv4_route(Ipv4Address::new(
            GATEWAY[0], GATEWAY[1], GATEWAY[2], GATEWAY[3],
        ))
        .ok();

    crate::serial::puts("[net] IP: 10.0.2.15/24, Gateway: 10.0.2.2\n");

    // Step 6: Create socket set.
    let sockets = SocketSet::new(vec![]);

    // Store everything in the global state.
    *NET_STACK.lock() = Some(NetworkStack {
        iface,
        device,
        sockets,
        handles: BTreeMap::new(),
        next_handle: 0,
        mac,
    });

    NET_AVAILABLE.store(true, Ordering::Relaxed);
    crate::serial::puts("[net] Network stack ready\n");
}

/// Poll the network stack. Should be called regularly from the main loop.
pub fn poll() {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return;
    }

    let mut guard = match NET_STACK.try_lock() {
        Some(g) => g,
        None => return,
    };

    let stack = match guard.as_mut() {
        Some(s) => s,
        None => return,
    };

    // Advance the timestamp by 1ms per poll (approximation).
    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let timestamp = Instant::from_millis(ms as i64);

    // Poll the smoltcp interface.
    stack.iface.poll(timestamp, &mut stack.device, &mut stack.sockets);
}

/// Return network information.
pub fn net_info() -> Option<NetworkInfo> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return None;
    }

    let guard = NET_STACK.lock();
    let stack = guard.as_ref()?;

    Some(NetworkInfo {
        mac: stack.mac,
        ip: IP_ADDR,
        gateway: GATEWAY,
        dns: DNS,
        status: "up",
    })
}

/// Open a TCP connection. Returns a handle index on success.
pub fn tcp_connect(addr: &str, port: u16) -> Result<usize, &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    let ip = parse_ipv4(addr).ok_or("invalid IPv4 address")?;

    let mut guard = NET_STACK.lock();
    let stack = guard.as_mut().ok_or("network not initialized")?;

    // Create a new TCP socket with buffers.
    let rx_buf = tcp::SocketBuffer::new(vec![0u8; 4096]);
    let tx_buf = tcp::SocketBuffer::new(vec![0u8; 4096]);
    let socket = tcp::Socket::new(rx_buf, tx_buf);

    // Add to the socket set.
    let smol_handle = stack.sockets.add(socket);

    // Get an ephemeral local port.
    let local_port = NEXT_PORT.fetch_add(1, Ordering::Relaxed) as u16;

    // Connect.
    let remote = (IpAddress::v4(ip[0], ip[1], ip[2], ip[3]), port);
    {
        let sock: &mut tcp::Socket = stack.sockets.get_mut(smol_handle);
        sock.connect(stack.iface.context(), remote, local_port)
            .map_err(|_| "tcp connect failed")?;
    }

    // Assign our handle index.
    let handle_idx = stack.next_handle;
    stack.next_handle += 1;
    stack.handles.insert(handle_idx, smol_handle);

    // Poll to send the SYN.
    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let now = Instant::from_millis(ms as i64);
    stack.iface.poll(now, &mut stack.device, &mut stack.sockets);

    Ok(handle_idx)
}

/// Send data on an open TCP connection.
pub fn tcp_send(handle: usize, data: &[u8]) -> Result<usize, &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    let mut guard = NET_STACK.lock();
    let stack = guard.as_mut().ok_or("network not initialized")?;

    let smol_handle = *stack.handles.get(&handle).ok_or("invalid socket handle")?;
    let sock: &mut tcp::Socket = stack.sockets.get_mut(smol_handle);

    let sent = sock.send_slice(data).map_err(|_| "tcp send failed")?;

    // Poll to actually transmit.
    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let now = Instant::from_millis(ms as i64);
    stack.iface.poll(now, &mut stack.device, &mut stack.sockets);

    Ok(sent)
}

/// Receive data from an open TCP connection.
pub fn tcp_recv(handle: usize) -> Result<Vec<u8>, &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    let mut guard = NET_STACK.lock();
    let stack = guard.as_mut().ok_or("network not initialized")?;

    // Poll first to process incoming packets.
    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let now = Instant::from_millis(ms as i64);
    stack.iface.poll(now, &mut stack.device, &mut stack.sockets);

    let smol_handle = *stack.handles.get(&handle).ok_or("invalid socket handle")?;
    let sock: &mut tcp::Socket = stack.sockets.get_mut(smol_handle);

    if !sock.can_recv() {
        return Ok(Vec::new()); // No data available yet (not an error).
    }

    let mut buf = vec![0u8; 4096];
    let n = sock.recv_slice(&mut buf).map_err(|_| "tcp recv failed")?;
    buf.truncate(n);
    Ok(buf)
}

/// Close a TCP connection.
pub fn tcp_close(handle: usize) -> Result<(), &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    let mut guard = NET_STACK.lock();
    let stack = guard.as_mut().ok_or("network not initialized")?;

    let smol_handle = *stack.handles.get(&handle).ok_or("invalid socket handle")?;
    let sock: &mut tcp::Socket = stack.sockets.get_mut(smol_handle);
    sock.close();

    // Poll to send the FIN.
    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let now = Instant::from_millis(ms as i64);
    stack.iface.poll(now, &mut stack.device, &mut stack.sockets);

    stack.handles.remove(&handle);

    Ok(())
}

/// Perform a simple HTTP/1.1 GET request.
///
/// This is a blocking-ish operation that polls in a tight loop until the
/// response is complete (or a timeout is reached). Not suitable for
/// production use, but handy for simple agent-driven HTTP requests.
pub fn http_get(host: &str, port: u16, path: &str) -> Result<String, &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    // For now, host must be an IP address (no DNS resolution).
    let _ip = parse_ipv4(host).ok_or("invalid host IP (DNS not supported)")?;

    // Build the HTTP request.
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: agenticOS/0.1\r\n\r\n",
        path, host
    );

    // Open connection.
    let handle = tcp_connect(host, port)?;

    // Wait for connection to be established (poll loop).
    for _ in 0..1000 {
        poll_inner()?;
        if is_connected(handle)? {
            break;
        }
    }

    if !is_connected(handle)? {
        tcp_close(handle).ok();
        return Err("connection timed out");
    }

    // Send the request.
    tcp_send(handle, request.as_bytes())?;

    // Poll to transmit.
    for _ in 0..100 {
        poll_inner()?;
    }

    // Receive the response (poll until connection closes or we get enough data).
    let mut response = Vec::new();
    for _ in 0..5000 {
        poll_inner()?;
        match tcp_recv(handle) {
            Ok(data) if !data.is_empty() => {
                response.extend_from_slice(&data);
            }
            Ok(_) => {
                // No data yet; check if connection is still alive.
                if !is_socket_active(handle)? && !response.is_empty() {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    // Close the connection.
    tcp_close(handle).ok();

    // Convert to string.
    String::from_utf8(response).map_err(|_| "response is not valid UTF-8")
}

// ── Internal Helpers ──

/// Poll without the public API's NET_AVAILABLE check (for use within
/// this module where we already hold the lock or know we're initialized).
pub fn poll_inner() -> Result<(), &'static str> {
    let mut guard = NET_STACK.lock();
    let stack = guard.as_mut().ok_or("network not initialized")?;

    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let now = Instant::from_millis(ms as i64);
    stack.iface.poll(now, &mut stack.device, &mut stack.sockets);
    Ok(())
}

/// Check if a TCP socket is in the connected (Established) state.
pub fn is_connected(handle: usize) -> Result<bool, &'static str> {
    let guard = NET_STACK.lock();
    let stack = guard.as_ref().ok_or("network not initialized")?;
    let smol_handle = *stack.handles.get(&handle).ok_or("invalid socket handle")?;
    let sock: &tcp::Socket = stack.sockets.get(smol_handle);
    Ok(sock.is_active() && sock.may_send() && sock.may_recv())
}

/// Check if a TCP socket is still active (not closed).
pub fn is_socket_active(handle: usize) -> Result<bool, &'static str> {
    let guard = NET_STACK.lock();
    let stack = guard.as_ref().ok_or("network not initialized")?;
    let smol_handle = *stack.handles.get(&handle).ok_or("invalid socket handle")?;
    let sock: &tcp::Socket = stack.sockets.get(smol_handle);
    Ok(sock.is_active())
}

/// Parse a dotted-decimal IPv4 address string into 4 octets.
pub fn parse_ipv4(s: &str) -> Option<[u8; 4]> {
    let mut octets = [0u8; 4];
    let mut idx = 0;
    for part in s.split('.') {
        if idx >= 4 {
            return None;
        }
        let n: u8 = part.parse().ok()?;
        octets[idx] = n;
        idx += 1;
    }
    if idx == 4 {
        Some(octets)
    } else {
        None
    }
}

/// Send raw bytes on a TCP socket (works with byte slices, not just strings).
pub fn tcp_send_bytes(handle: usize, data: &[u8]) -> Result<usize, &'static str> {
    // This delegates to tcp_send, which already handles byte slices.
    tcp_send(handle, data)
}

/// Receive into a caller-provided buffer. Returns number of bytes read.
/// Returns Ok(0) if no data is available yet (non-blocking).
pub fn tcp_recv_into(handle: usize, buf: &mut [u8]) -> Result<usize, &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    let mut guard = NET_STACK.lock();
    let stack = guard.as_mut().ok_or("network not initialized")?;

    // Poll first to process incoming packets.
    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let now = Instant::from_millis(ms as i64);
    stack.iface.poll(now, &mut stack.device, &mut stack.sockets);

    let smol_handle = *stack.handles.get(&handle).ok_or("invalid socket handle")?;
    let sock: &mut tcp::Socket = stack.sockets.get_mut(smol_handle);

    if !sock.can_recv() {
        return Ok(0); // No data available yet (not an error).
    }

    let n = sock.recv_slice(buf).map_err(|_| "tcp recv failed")?;
    Ok(n)
}

/// Perform a simple HTTP/1.1 POST request (plain HTTP, not HTTPS).
///
/// This is a blocking-ish operation that polls in a tight loop until the
/// response is complete (or a timeout is reached).
pub fn http_post(host: &str, port: u16, path: &str, content_type: &str, body: &[u8]) -> Result<String, &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    // For now, host must be an IP address (no DNS resolution).
    let _ip = parse_ipv4(host).ok_or("invalid host IP (DNS not supported yet)")?;

    // Build the HTTP request.
    let header = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nUser-Agent: agenticOS/0.1\r\n\r\n",
        path, host, content_type, body.len()
    );

    // Open connection.
    let handle = tcp_connect(host, port)?;

    // Wait for connection to be established (poll loop).
    for _ in 0..2000 {
        poll_inner()?;
        if is_connected(handle)? {
            break;
        }
    }

    if !is_connected(handle)? {
        tcp_close(handle).ok();
        return Err("connection timed out");
    }

    // Send the header.
    tcp_send(handle, header.as_bytes())?;

    // Send the body.
    let mut sent = 0;
    while sent < body.len() {
        poll_inner()?;
        match tcp_send(handle, &body[sent..]) {
            Ok(n) => sent += n,
            Err(_) => break,
        }
    }

    // Poll to transmit.
    for _ in 0..200 {
        poll_inner()?;
    }

    // Receive the response (poll until connection closes or we get enough data).
    let mut response = Vec::new();
    for _ in 0..10000 {
        poll_inner()?;
        match tcp_recv(handle) {
            Ok(data) if !data.is_empty() => {
                response.extend_from_slice(&data);
                // Check if we've received the complete response by looking for
                // Content-Length or end of chunked transfer.
                // Simple heuristic: if we've seen the headers and got enough body, break.
                if response_complete(&response) {
                    break;
                }
            }
            Ok(_) => {
                // No data yet; check if connection is still alive.
                if !is_socket_active(handle)? && !response.is_empty() {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    // Close the connection.
    tcp_close(handle).ok();

    // Convert to string.
    String::from_utf8(response).map_err(|_| "response is not valid UTF-8")
}

/// Check if an HTTP response is complete based on Content-Length header.
fn response_complete(data: &[u8]) -> bool {
    // Find the end of headers (\r\n\r\n)
    let header_end = data.windows(4).position(|w| w == b"\r\n\r\n");
    let header_end = match header_end {
        Some(pos) => pos + 4,
        None => return false,
    };

    // Look for Content-Length header
    let header_str = match core::str::from_utf8(&data[..header_end]) {
        Ok(s) => s,
        Err(_) => return false,
    };

    for line in header_str.split("\r\n") {
        if let Some(val) = line.strip_prefix("Content-Length: ")
            .or_else(|| line.strip_prefix("content-length: "))
        {
            if let Ok(len) = val.trim().parse::<usize>() {
                return data.len() >= header_end + len;
            }
        }
    }

    // If no Content-Length, we can't easily determine completeness.
    // Return false and let the timeout/close handle it.
    false
}

/// Send a UDP packet and receive a response.
/// Used internally by the DNS resolver.
/// `dest_ip` is a 4-byte IPv4 address, `dest_port` is the destination port.
/// Returns the response data.
pub fn udp_query(dest_ip: [u8; 4], dest_port: u16, data: &[u8]) -> Result<Vec<u8>, &'static str> {
    if !NET_AVAILABLE.load(Ordering::Relaxed) {
        return Err("network not available");
    }

    let mut guard = NET_STACK.lock();
    let stack = guard.as_mut().ok_or("network not initialized")?;

    // Create a UDP socket.
    let rx_buf = udp::PacketBuffer::new(
        vec![udp::PacketMetadata::EMPTY; 4],
        vec![0u8; 2048],
    );
    let tx_buf = udp::PacketBuffer::new(
        vec![udp::PacketMetadata::EMPTY; 4],
        vec![0u8; 2048],
    );
    let socket = udp::Socket::new(rx_buf, tx_buf);
    let udp_handle = stack.sockets.add(socket);

    // Bind to an ephemeral local port.
    let local_port = NEXT_PORT.fetch_add(1, Ordering::Relaxed) as u16;
    {
        let sock: &mut udp::Socket = stack.sockets.get_mut(udp_handle);
        sock.bind(local_port).map_err(|_| "udp bind failed")?;
    }

    // Send the query.
    let dest = IpEndpoint::new(
        IpAddress::v4(dest_ip[0], dest_ip[1], dest_ip[2], dest_ip[3]),
        dest_port,
    );
    {
        let sock: &mut udp::Socket = stack.sockets.get_mut(udp_handle);
        sock.send_slice(data, dest).map_err(|_| "udp send failed")?;
    }

    // Poll to transmit.
    let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
    let now = Instant::from_millis(ms as i64);
    stack.iface.poll(now, &mut stack.device, &mut stack.sockets);

    // Wait for a response.
    let mut result = Vec::new();
    for _ in 0..3000 {
        let ms = TIMESTAMP_MS.fetch_add(1, Ordering::Relaxed);
        let now = Instant::from_millis(ms as i64);
        stack.iface.poll(now, &mut stack.device, &mut stack.sockets);

        let sock: &mut udp::Socket = stack.sockets.get_mut(udp_handle);
        if sock.can_recv() {
            let mut buf = vec![0u8; 1024];
            match sock.recv_slice(&mut buf) {
                Ok((n, _endpoint)) => {
                    result.extend_from_slice(&buf[..n]);
                    break;
                }
                Err(_) => {}
            }
        }
    }

    // Remove the socket.
    stack.sockets.remove(udp_handle);

    if result.is_empty() {
        Err("udp: no response received")
    } else {
        Ok(result)
    }
}

/// Log a MAC address in XX:XX:XX:XX:XX:XX format.
fn log_mac(mac: &[u8; 6]) {
    let hex = b"0123456789abcdef";
    for (i, byte) in mac.iter().enumerate() {
        if i > 0 {
            crate::serial::put_byte(b':');
        }
        crate::serial::put_byte(hex[(*byte >> 4) as usize]);
        crate::serial::put_byte(hex[(*byte & 0x0F) as usize]);
    }
}

