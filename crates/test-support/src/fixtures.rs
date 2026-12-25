use crate::{paths, yaml};
use anyhow::Result;
use k8s_openapi::api::apps::v1::Deployment;

/// Load the running `WordPress` workload used by the controller and recovery tests.
///
/// # Errors
/// Returns an error if the shared fixture is missing or malformed.
pub fn wordpress_deployment() -> Result<Deployment> {
    yaml::load(&paths::fixtures().join("wordpress-deployment.yaml"))
}
