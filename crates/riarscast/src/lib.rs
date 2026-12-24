//! RIARSCast: many RIARS stations on one streaming server (`docs/riarscast.md`).
//!
//! Each station is its own `riars-server --remote-profile` process, listening on
//! 127.0.0.1 with its own token and data folder. This crate keeps the list of stations
//! (`store`), their folders (`paths`) and the processes (`supervisor`).

pub mod accounts;
pub mod audit;
pub mod auth;
pub mod authz;
pub mod backup;
pub mod dj;
mod hls;
pub mod icecast;
pub mod import;
pub mod country;
pub mod listeners;
pub mod paths;
pub mod plays;
pub mod proxy;
pub mod podcasts;
pub mod recordings;
pub mod station;
pub mod store;
pub mod stream;
pub mod supervisor;
pub mod upload;
pub mod users;
pub mod web;
pub mod webhooks;
