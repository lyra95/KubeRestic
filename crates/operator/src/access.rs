use crate::api::BackupPlan;
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::{
    authorization::v1::{ResourceAttributes, SubjectAccessReview},
    core::v1::{Pod, ServiceAccount},
};
use kube::{Api, Client, ResourceExt, api::PostParams};

pub const WORKER: &str = "kuberestic-worker";

pub fn is_worker(pod: &Pod) -> bool {
    pod.spec
        .as_ref()
        .and_then(|s| s.service_account_name.as_deref())
        == Some(WORKER)
}

pub async fn verify(client: &Client, plan: &BackupPlan) -> Result<()> {
    let namespace = plan.namespace().context("missing namespace")?;
    let name = plan.name_any();
    let account = Api::<ServiceAccount>::namespaced(client.clone(), &namespace)
        .get_opt(WORKER)
        .await?
        .with_context(|| {
            format!("missing ServiceAccount {namespace}/{WORKER}, install deploy/worker/rbac.yaml")
        })?;
    ensure!(
        account.metadata.deletion_timestamp.is_none(),
        "ServiceAccount {namespace}/{WORKER} is terminating"
    );
    let user = format!("system:serviceaccount:{namespace}:{WORKER}");
    let mut review = SubjectAccessReview::default();
    review.spec.user = Some(user.clone());
    review.spec.uid = account.uid();
    review.spec.groups = Some(vec![
        "system:authenticated".into(),
        "system:serviceaccounts".into(),
        format!("system:serviceaccounts:{namespace}"),
    ]);
    review.spec.resource_attributes = Some(ResourceAttributes {
        group: Some("kuberestic.io".into()),
        resource: Some("backupplans".into()),
        namespace: Some(namespace.clone()),
        name: Some(name.clone()),
        verb: Some("get".into()),
        ..ResourceAttributes::default()
    });
    let result = Api::<SubjectAccessReview>::all(client.clone())
        .create(&PostParams::default(), &review)
        .await
        .context("cannot review worker permissions")?;
    let status = result
        .status
        .context("missing worker permission review status")?;
    ensure!(
        status.allowed,
        "{user} cannot get backupplans {namespace}/{name}, check the worker RoleBindings"
    );
    Ok(())
}
