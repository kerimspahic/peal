//! peal-core: the half of Peal that isn't drawing or macOS plumbing, shared with Carillon (Windows).
//!
//! Anything here must build and pass its tests on both macOS and Windows.

pub mod announce;
pub mod claude;
pub mod config;
pub mod guard;
pub mod home;
pub mod hook;
pub mod install;
pub mod panel_view;
pub mod prepare;
pub mod store;
pub mod theme;
pub mod transcript;
