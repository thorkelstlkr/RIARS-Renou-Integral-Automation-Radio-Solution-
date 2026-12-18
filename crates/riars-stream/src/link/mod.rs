//! The low-latency link of a DJ (docs/udp-dj.md): Opus frames over UDP, each packet
//! sealed with ChaCha20-Poly1305. The session and its keys come over the TLS of the
//! direct entrance, so UDP carries no handshake of its own.
//!
//! `packet` seals and opens packets and refuses replays; `reorder` puts the frames back
//! in order and says which were lost. Neither touches the network or the clock.

pub mod packet;
pub mod reorder;
