// net/dns.rs — Simple DNS resolver for agenticOS
//
// Resolves hostnames to IPv4 addresses by sending DNS queries to QEMU's
// built-in DNS server at 10.0.2.3 over UDP port 53.

use alloc::vec::Vec;

/// QEMU user-mode networking DNS server address.
const DNS_SERVER: [u8; 4] = [10, 0, 2, 3];
const DNS_PORT: u16 = 53;

/// Resolve a hostname to an IPv4 address.
///
/// Sends a DNS A record query to 10.0.2.3:53 and parses the response.
/// Returns the first A record IP address found.
pub fn resolve(hostname: &str) -> Result<[u8; 4], &'static str> {
    crate::serial::puts("[dns] Resolving: ");
    crate::serial::puts(hostname);
    crate::serial::puts("\n");

    // Build the DNS query packet.
    let query = build_query(hostname, 0x1234)?;

    // Send the query via UDP and get the response.
    let response = super::stack::udp_query(DNS_SERVER, DNS_PORT, &query)?;

    // Parse the response to extract the A record.
    let ip = parse_response(&response)?;

    crate::serial::puts("[dns] Resolved to: ");
    crate::serial::puts(&alloc::format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]));
    crate::serial::puts("\n");

    Ok(ip)
}

/// Build a DNS query packet for an A record lookup.
///
/// DNS packet format:
/// - Header: 12 bytes (ID, Flags, QDCount, ANCount, NSCount, ARCount)
/// - Question: encoded hostname + QType(2) + QClass(2)
fn build_query(hostname: &str, id: u16) -> Result<Vec<u8>, &'static str> {
    let mut packet = Vec::with_capacity(64);

    // ── Header (12 bytes) ──
    // Transaction ID
    packet.push((id >> 8) as u8);
    packet.push((id & 0xFF) as u8);
    // Flags: standard query, recursion desired (0x0100)
    packet.push(0x01);
    packet.push(0x00);
    // QDCount = 1
    packet.push(0x00);
    packet.push(0x01);
    // ANCount = 0
    packet.push(0x00);
    packet.push(0x00);
    // NSCount = 0
    packet.push(0x00);
    packet.push(0x00);
    // ARCount = 0
    packet.push(0x00);
    packet.push(0x00);

    // ── Question section ──
    // Encode hostname as DNS labels (length-prefixed segments)
    for label in hostname.split('.') {
        if label.is_empty() {
            return Err("dns: empty label in hostname");
        }
        if label.len() > 63 {
            return Err("dns: label too long");
        }
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    // Terminating zero-length label
    packet.push(0x00);

    // QType = 1 (A record)
    packet.push(0x00);
    packet.push(0x01);
    // QClass = 1 (IN)
    packet.push(0x00);
    packet.push(0x01);

    Ok(packet)
}

/// Parse a DNS response and extract the first A record IPv4 address.
fn parse_response(data: &[u8]) -> Result<[u8; 4], &'static str> {
    if data.len() < 12 {
        return Err("dns: response too short");
    }

    // Check response flags
    let flags = ((data[2] as u16) << 8) | (data[3] as u16);
    let qr = (flags >> 15) & 1;
    let rcode = flags & 0x0F;

    if qr != 1 {
        return Err("dns: not a response");
    }
    if rcode != 0 {
        return Err("dns: query failed (non-zero rcode)");
    }

    let qdcount = ((data[4] as u16) << 8) | (data[5] as u16);
    let ancount = ((data[6] as u16) << 8) | (data[7] as u16);

    if ancount == 0 {
        return Err("dns: no answer records");
    }

    // Skip the question section
    let mut pos = 12;
    for _ in 0..qdcount {
        pos = skip_name(data, pos)?;
        pos += 4; // QType(2) + QClass(2)
    }

    // Parse answer records, looking for the first A record
    for _ in 0..ancount {
        if pos >= data.len() {
            return Err("dns: truncated answer");
        }

        // Skip the name (may be a pointer)
        pos = skip_name(data, pos)?;

        if pos + 10 > data.len() {
            return Err("dns: truncated answer record");
        }

        let rtype = ((data[pos] as u16) << 8) | (data[pos + 1] as u16);
        let _rclass = ((data[pos + 2] as u16) << 8) | (data[pos + 3] as u16);
        // TTL is at pos+4..pos+8
        let rdlength = ((data[pos + 8] as u16) << 8) | (data[pos + 9] as u16);
        pos += 10;

        if rtype == 1 && rdlength == 4 {
            // A record - IPv4 address
            if pos + 4 > data.len() {
                return Err("dns: truncated A record data");
            }
            return Ok([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
        }

        // Skip this record's data
        pos += rdlength as usize;
    }

    Err("dns: no A record found in response")
}

/// Skip a DNS name in a packet (handling compression pointers).
/// Returns the position after the name in the packet.
/// When a compression pointer is encountered, we return the position
/// right after the pointer (2 bytes) since that's where the next field starts.
fn skip_name(data: &[u8], start: usize) -> Result<usize, &'static str> {
    let mut pos = start;
    // The "return position" is where we continue reading after the name.
    // If we encounter a pointer, the return position is right after the pointer.
    // If we don't, the return position is after the terminating zero.
    let mut return_pos: Option<usize> = None;
    let mut max_steps = 128; // prevent infinite loops

    loop {
        if pos >= data.len() {
            return Err("dns: name extends beyond packet");
        }

        max_steps -= 1;
        if max_steps == 0 {
            return Err("dns: name too complex");
        }

        let len = data[pos];

        if len == 0 {
            // End of name
            return Ok(return_pos.unwrap_or(pos + 1));
        }

        if (len & 0xC0) == 0xC0 {
            // Compression pointer (2 bytes)
            if pos + 1 >= data.len() {
                return Err("dns: truncated compression pointer");
            }
            // If this is the first pointer, record return position
            if return_pos.is_none() {
                return_pos = Some(pos + 2);
            }
            // Follow the pointer
            let offset = (((len & 0x3F) as usize) << 8) | (data[pos + 1] as usize);
            pos = offset;
            continue;
        }

        // Regular label: length byte + label content
        pos += 1 + (len as usize);
    }
}
