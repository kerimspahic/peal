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

#[cfg(all(test, windows))]
mod windows_paths {
    use crate::{claude, store};

    #[test]
    fn a_windows_folder_is_named_by_its_last_part() {
        assert_eq!(
            store::project_name(r"C:\Users\me\projects\carillon"),
            "carillon"
        );
        assert_eq!(
            store::project_name(r"C:\Users\me\projects\carillon\"),
            "carillon"
        );
    }

    #[test]
    fn a_windows_worktree_belongs_to_its_repository() {
        let folder = claude::session_folder(None, r"C:\code\carillon\.claude\worktrees\dispatch-1");
        assert_eq!(folder, r"C:\code\carillon");
        assert_eq!(
            claude::session_folder(Some(r"C:\code\api\"), "C:/elsewhere"),
            r"C:\code\api"
        );
    }
}
