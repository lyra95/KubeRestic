use crate::{paths, yaml};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use std::path::Path;

#[derive(Deserialize)]
pub struct Kustomization {
    pub namespace: String,
    pub resources: Vec<String>,
}

/// # Errors
/// Returns an error if the example or its Kustomization cannot be loaded.
pub fn load<T: DeserializeOwned>(directory: impl AsRef<Path>) -> Result<(Kustomization, T)> {
    let root = paths::examples().join(directory);
    let config = yaml::load(&root.join("kustomization.yaml"))?;
    let path = root.join("backup.yaml");
    // Kubernetes represents externally tagged enums as mappings, not YAML tags.
    let raw: serde_json::Value = yaml::load(&path)?;
    ensure!(
        raw["kind"] == "BackupPlan",
        "expected a BackupPlan in {}",
        path.display()
    );
    let manifest =
        serde_json::from_value(raw).with_context(|| format!("decoding {}", path.display()))?;
    Ok((config, manifest))
}
