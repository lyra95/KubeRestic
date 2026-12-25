use anyhow::{Context, Result, ensure};
use k8s_openapi::api::core::v1::ServiceAccount;
use kube::{Api, Client};

pub const WORKER: &str = "kuberestic-worker";

pub async fn check_worker(client: &Client, namespace: &str) -> Result<()> {
    let account=Api::<ServiceAccount>::namespaced(client.clone(),namespace).get_opt(WORKER).await?
        .with_context(||format!("missing ServiceAccount {namespace}/{WORKER}, install deploy/worker/rbac.yaml in {namespace}"))?;
    ensure!(
        account.metadata.deletion_timestamp.is_none(),
        "ServiceAccount {namespace}/{WORKER} is terminating"
    );
    Ok(())
}
