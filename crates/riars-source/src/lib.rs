//! What every entrance for DJs reads from a source client (RIARSCast and riars-server):
//! the request head, the title updates and the limits of failed attempts. No network here.

pub mod head;
pub mod limits;

pub use head::percent_bytes;
