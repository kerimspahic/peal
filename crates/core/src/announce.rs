//! How an event is announced: where it came from and which sound it carries.
//! Drawing the announcement is each app's own business (Peal's banner, Carillon's toast).

use crate::claude::Kind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Default,
    /// A system sound, by name.
    Named(&'static str),
    Silent,
}

/// Where an event came from, which decides whether and how it's announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Claude(Kind),
    Spotify,
    /// `peal notify`.
    Script,
}
