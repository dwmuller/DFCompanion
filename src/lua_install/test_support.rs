//! Helpers shared by the installation tests.
//!
//! These are compiled only for tests. They deliberately avoid a temporary-file
//! dependency: the installation code only needs a directory that is unique per
//! test and is cleaned up afterwards.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A temporary directory that removes itself when the test ends.
pub(crate) struct TestDir {
    path: PathBuf,
}

impl TestDir {
    pub(crate) fn new(name: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "dfcompanion-test-{}-{}-{}",
            name,
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temporary directory is created");
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(super) fn write_file(root: &Path, relative_path: &str, contents: &[u8]) {
    let path = root.join(relative_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent directory is created");
    }
    std::fs::write(path, contents).expect("file is written");
}

pub(super) fn read_file(root: &Path, relative_path: &str) -> Vec<u8> {
    std::fs::read(root.join(relative_path)).expect("file is read")
}
