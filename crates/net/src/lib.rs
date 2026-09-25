//! Networking helpers shared across the workspace.
//!
//! Pure std, so everything here builds and tests on any host: Wake-on-LAN, a TCP
//! liveness probe, and a minimal loopback HTTP client.

pub mod http;
pub mod probe;
pub mod wol;
