// net/mod.rs — Network stack coordinator
//
// Provides the public API for the agenticOS network stack:
//   - VirtIO-net device driver (via virtio-drivers crate)
//   - smoltcp TCP/IP stack with static IP configuration
//   - TCP socket operations and simple HTTP client
//   - DNS resolver (UDP-based)
//   - TLS support (native or proxy fallback)

pub mod virtio_hal;
pub mod device;
pub mod stack;
pub mod dns;
pub mod tls;

pub use stack::{init, poll, net_info, tcp_connect, tcp_send, tcp_recv, tcp_close, http_get};
pub use stack::{http_post, tcp_send_bytes, tcp_recv_into};
pub use dns::resolve as dns_resolve;
