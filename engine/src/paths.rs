//! Where a path really leads, for deciding whether something may be written there.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

/// Makes `path` absolute and follows symlinks and `..` in the part that already exists. The error names the
/// part that could not be resolved.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf, (PathBuf, io::Error)> {
    let absolute = std::path::absolute(path).map_err(|e| (path.to_path_buf(), e))?;
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => {
                resolved.push(other);
                match fs::symlink_metadata(&resolved) {
                    Ok(_) => resolved = fs::canonicalize(&resolved).map_err(|e| (resolved.clone(), e))?,
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err((resolved, error)),
                }
            }
        }
    }
    Ok(resolved)
}
