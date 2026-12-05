//! Each fixture owns its directory, including when multiple test binaries run together.
use super::Studio;
use std::ops::Deref;
use tempfile::TempDir;

pub(crate) struct TestStudio {
    studio: Studio,
    _directory: TempDir,
}

pub(crate) fn studio(tag: &str) -> TestStudio {
    let directory = tempfile::Builder::new()
        .prefix(&format!("atelier-{tag}-"))
        .tempdir()
        .unwrap();
    TestStudio {
        studio: Studio::with_home(directory.path().join("home")),
        _directory: directory,
    }
}

impl Deref for TestStudio {
    type Target = Studio;
    fn deref(&self) -> &Studio {
        &self.studio
    }
}
