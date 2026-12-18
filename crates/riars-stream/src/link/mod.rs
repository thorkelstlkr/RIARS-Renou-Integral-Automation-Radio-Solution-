//! The low-latency link of a DJ (docs/udp-dj.md): Opus frames over UDP, each packet
//! sealed with ChaCha20-Poly1305. The session and its keys come over the TLS of the
//! direct entrance, so UDP carries no handshake of its own.
//!
//! `packet` seals and opens packets and refuses replays; `reorder` puts the frames back
//! in order and says which were lost. Neither touches the network or the clock.
//! `station` is the station's end: the session, and the frames into the engine.

pub mod packet;
pub mod reorder;
pub mod client;
mod resample;
pub(crate) mod station;

pub use client::LinkService;
pub use station::SessionInfo;
