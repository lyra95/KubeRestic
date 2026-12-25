use crate::{paths, yaml};
use anyhow::{Context, Result};
use k8s_openapi::api::{apps::v1::Deployment, rbac::v1::ClusterRole};
use serde::Deserialize;

/// # Errors
/// Returns an error if the controller manifest is missing or invalid.
pub fn controller_deployment() -> Result<Deployment> {
    yaml::load(&paths::deploy().join("deployment.yaml"))
}

/// # Errors
/// Returns an error if the RBAC manifest or a role is invalid.
pub fn cluster_roles() -> Result<Vec<ClusterRole>> {
    let path = paths::deploy().join("rbac.yaml");
    let text = yaml::read(&path)?;
    let mut roles = Vec::new();
    for document in serde_yaml_ng::Deserializer::from_str(&text) {
        let resource = serde_yaml_ng::Value::deserialize(document)?;
        if resource["kind"] == "ClusterRole" {
            roles.push(
                serde_yaml_ng::from_value(resource).context("invalid ClusterRole in rbac.yaml")?,
            );
        }
    }
    Ok(roles)
}
