// net/tls.rs — Native TLS 1.3 for agenticOS
//
// Uses embedded-tls (RustCrypto-backed) for TLS 1.3 handshake and
// encrypted I/O. Wraps our TCP sockets with blocking embedded-io
// traits and provides a synchronous HTTPS POST function.
//
// RNG: x86_64 RDRAND instruction (hardware random).
// Cert verification: disabled (NoVerify) for demo.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use embedded_tls::blocking::*;

// ── RDRAND-based RNG ──

pub struct RdRandRng;

impl rand_core::CryptoRng for RdRandRng {}

impl rand_core::RngCore for RdRandRng {
    fn next_u32(&mut self) -> u32 {
        self.next_u64() as u32
    }

    fn next_u64(&mut self) -> u64 {
        let mut val: u64;
        unsafe {
            // RDRAND instruction: sets CF=1 on success
            // Retry up to 10 times if it fails
            let mut ok: u8;
            for _ in 0..10 {
                core::arch::asm!(
                    "rdrand {val}",
                    "setc {ok}",
                    val = out(reg) val,
                    ok = out(reg_byte) ok,
                );
                if ok != 0 {
                    return val;
                }
            }
        }
        // Fallback: should not happen on QEMU
        0xDEAD_BEEF_CAFE_BABE
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        let mut i = 0;
        while i < dest.len() {
            let val = self.next_u64();
            let bytes = val.to_ne_bytes();
            let remaining = dest.len() - i;
            let copy_len = remaining.min(8);
            dest[i..i + copy_len].copy_from_slice(&bytes[..copy_len]);
            i += copy_len;
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

// ── TCP Stream wrapper for embedded-io (blocking) ──

struct TcpStream {
    handle: usize,
}

#[derive(Debug)]
pub struct TlsError;

impl embedded_io::Error for TlsError {
    fn kind(&self) -> embedded_io::ErrorKind {
        embedded_io::ErrorKind::Other
    }
}

impl embedded_io::ErrorType for TcpStream {
    type Error = TlsError;
}

impl embedded_io::Read for TcpStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, TlsError> {
        // Poll the network stack and try to receive data.
        // Loop until we get some data or timeout.
        for _ in 0..50000 {
            let _ = crate::net::stack::poll_inner();
            match crate::net::stack::tcp_recv_into(self.handle, buf) {
                Ok(n) if n > 0 => return Ok(n),
                Ok(_) => {} // No data yet, keep polling
                Err(_) => return Err(TlsError),
            }
        }
        Err(TlsError) // Timeout
    }
}

impl embedded_io::Write for TcpStream {
    fn write(&mut self, buf: &[u8]) -> Result<usize, TlsError> {
        // Send data, polling to ensure transmission.
        let n = crate::net::stack::tcp_send_bytes(self.handle, buf)
            .map_err(|_| TlsError)?;
        // Poll to actually transmit
        for _ in 0..50 {
            let _ = crate::net::stack::poll_inner();
        }
        Ok(n)
    }

    fn flush(&mut self) -> Result<(), TlsError> {
        for _ in 0..100 {
            let _ = crate::net::stack::poll_inner();
        }
        Ok(())
    }
}

// ── Helpers ──

/// Write all bytes to a TLS connection, looping until complete.
fn write_all_tls<S: embedded_io::Read + embedded_io::Write>(
    tls: &mut TlsConnection<S, Aes128GcmSha256>,
    mut buf: &[u8],
) -> Result<(), embedded_tls::TlsError> {
    while !buf.is_empty() {
        let n = tls.write(buf)?;
        buf = &buf[n..];
    }
    Ok(())
}

// ── Public API ──

/// Perform an HTTPS POST request using native TLS 1.3.
///
/// Resolves the hostname via DNS, opens a TCP connection, performs the
/// TLS handshake, sends the HTTP request, and returns the raw response.
pub fn https_post(
    host: &str,
    port: u16,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<String, &'static str> {
    crate::serial::puts("[tls] Resolving ");
    crate::serial::puts(host);
    crate::serial::puts("...\n");

    // Step 1: DNS resolve
    let ip = crate::net::dns::resolve(host)?;
    let ip_str = format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
    crate::serial::puts("[tls] Resolved to ");
    crate::serial::puts(&ip_str);
    crate::serial::puts("\n");

    // Step 2: TCP connect
    let tcp_handle = crate::net::tcp_connect(&ip_str, port)?;

    // Wait for TCP connection
    for _ in 0..5000 {
        let _ = crate::net::stack::poll_inner();
        if crate::net::stack::is_connected(tcp_handle).unwrap_or(false) {
            break;
        }
    }
    if !crate::net::stack::is_connected(tcp_handle).unwrap_or(false) {
        crate::net::tcp_close(tcp_handle).ok();
        return Err("tls: TCP connection timed out");
    }
    crate::serial::puts("[tls] TCP connected\n");

    // Step 3: TLS handshake
    let tcp_stream = TcpStream { handle: tcp_handle };

    let mut read_buf = vec![0u8; 16384];
    let mut write_buf = vec![0u8; 16384];
    let mut rng = RdRandRng;

    let config = TlsConfig::new().with_server_name(host);

    let mut tls: TlsConnection<TcpStream, Aes128GcmSha256> =
        TlsConnection::new(tcp_stream, &mut read_buf, &mut write_buf);

    crate::serial::puts("[tls] Starting TLS 1.3 handshake...\n");

    tls.open::<RdRandRng, NoVerify>(TlsContext::new(&config, &mut rng))
        .map_err(|_| "tls: handshake failed")?;

    crate::serial::puts("[tls] TLS handshake complete!\n");

    // Step 4: Build and send HTTP request over TLS
    let mut request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        path, host, body.len()
    );
    for (key, val) in headers {
        request.push_str(key);
        request.push_str(": ");
        request.push_str(val);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");

    write_all_tls(&mut tls, request.as_bytes())
        .map_err(|_| "tls: failed to send request headers")?;
    write_all_tls(&mut tls, body)
        .map_err(|_| "tls: failed to send request body")?;
    tls.flush().map_err(|_| "tls: flush failed")?;

    crate::serial::puts("[tls] Request sent, waiting for response...\n");

    // Step 5: Read response
    let mut response = Vec::new();
    let mut buf = [0u8; 4096];
    for _ in 0..100 {
        match tls.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                response.extend_from_slice(&buf[..n]);
                // Check if HTTP response is complete
                if http_response_complete(&response) {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    // Step 6: Close TLS connection
    let _ = tls.close();
    crate::net::tcp_close(tcp_handle).ok();

    let resp_str = String::from_utf8(response)
        .map_err(|_| "tls: response is not valid UTF-8")?;

    crate::serial::puts("[tls] Got response (");
    crate::serial::puts(&format!("{} bytes)\n", resp_str.len()));

    Ok(resp_str)
}

/// Check if an HTTP response is complete based on Content-Length header.
fn http_response_complete(data: &[u8]) -> bool {
    let header_end = data.windows(4).position(|w| w == b"\r\n\r\n");
    let header_end = match header_end {
        Some(pos) => pos + 4,
        None => return false,
    };

    let header_str = match core::str::from_utf8(&data[..header_end]) {
        Ok(s) => s,
        Err(_) => return false,
    };

    for line in header_str.split("\r\n") {
        let line_lower: String = line.chars().map(|c| c.to_ascii_lowercase()).collect();
        if let Some(val) = line_lower.strip_prefix("content-length: ") {
            if let Ok(len) = val.trim().parse::<usize>() {
                return data.len() >= header_end + len;
            }
        }
    }

    false
}

/// Initialize the TLS subsystem.
pub fn init() {
    crate::serial::puts("[tls] Native TLS 1.3 (embedded-tls + RustCrypto) ready\n");
    crate::serial::puts("[tls] RNG: x86_64 RDRAND\n");
    crate::serial::puts("[tls] Cipher: TLS_AES_128_GCM_SHA256\n");
}

/// Get TLS status information.
pub fn status() -> &'static str {
    "native"
}
