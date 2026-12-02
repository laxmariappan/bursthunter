use std::fs;
use std::path::Path;

use tempfile::TempDir;

/// A throwaway directory under `.bursthunter-data/fixtures/`.
pub fn temp_dir() -> TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.bursthunter-data/fixtures");
    fs::create_dir_all(&root).unwrap();
    tempfile::Builder::new().prefix("test-").tempdir_in(root).unwrap()
}
