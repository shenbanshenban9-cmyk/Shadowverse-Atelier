//! 为 CLI 和桌面端编排多服资源、编辑事务与配置包。
//! 由各格式库处理二进制读写，核心层独立于界面。

pub mod backup;
mod bundles;
pub mod card_layers;
pub mod cards;
pub mod context;
pub mod cross_server;
pub mod diagnostics;
pub mod foil;
pub mod home;
pub mod leaders;
pub mod master_edits;
pub mod packs;
pub mod profiles;
pub mod resource_watch;
pub mod stages;
pub mod texture_io;
pub use context::AtelierContext;
pub mod pack_crypto;
pub mod transaction;
pub use anyhow::Result;

/// 两个前端共用的工作区版本。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// macOS can place TMPDIR under /var, a symlink to /private/var.
// Resolve only the fixture parent. Links inside fixtures must still be rejected.
#[cfg(test)]
fn test_tempdir() -> std::io::Result<tempfile::TempDir> {
    let root = std::env::temp_dir();
    #[cfg(unix)]
    let root = root.canonicalize()?;
    tempfile::tempdir_in(root)
}

#[test]
fn package_identity() {
    assert_eq!(env!("CARGO_PKG_NAME"), "atelier-core");
}
