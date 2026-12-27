//! The only boundary for Git processes.
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};
pub mod activity;
pub mod ops;
pub mod read;
static GIT: OnceLock<PathBuf> = OnceLock::new();
pub fn set_git_path(path: PathBuf) {
    let _ = GIT.set(path);
}
pub fn git_path() -> &'static Path {
    GIT.get_or_init(|| PathBuf::from("git")).as_path()
}
