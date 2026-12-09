#[allow(clippy::module_inception)] // playlist::playlist holds the Playlist type; renaming moves many paths for nothing
pub mod playlist;
pub mod scheduler;
pub mod tabs;
