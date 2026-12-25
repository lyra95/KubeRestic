use std::path::{Path, PathBuf};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

#[must_use]
pub fn deploy() -> PathBuf {
    Path::new(ROOT).join("deploy")
}

#[must_use]
pub fn crd() -> PathBuf {
    deploy().join("backupplans.generated.yaml")
}

#[must_use]
pub fn examples() -> PathBuf {
    Path::new(ROOT).join("examples")
}

pub(crate) fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}
