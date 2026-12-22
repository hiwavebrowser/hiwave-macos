//! Site data on disk (SITE-STORAGE): what a page keeps between runs of the app.
//!
//! Every area is keyed by a [`Partition`], the (top-level site, origin) pair, so a frame of one
//! origin under two different sites sees two different stores. A document with an opaque origin
//! gets none. Values are not encrypted at rest: the files are the user's own (0700 directory,
//! 0600 files), as Chrome's are. See `docs/design/SITE_STORAGE.md`.

pub mod local;
mod partition;

pub use local::{LocalStore, StorageError};
pub use partition::Partition;

/// Make `dir` (and its parents) and leave it readable only by the user.
pub(crate) fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Create `path` empty and readable only by the user, before SQLite opens it.
pub(crate) fn private_file(path: &std::path::Path) -> std::io::Result<()> {
    if !path.exists() {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The umask may have masked the mode on create: set it exactly.
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}
