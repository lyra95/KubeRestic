use crate::{Settings, api::BackupPlan};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::{
    authorization::v1::{ResourceAttributes, SubjectAccessReview},
    core::v1::ServiceAccount,
};
use kube::{Api, Client, ResourceExt, api::PostParams};

pub const WORKER: &str = "kuberestic-worker";
pub const DEFAULTS: &str = "kuberestic-credentials";

pub async fn check_worker(
    client: &Client,
    namespace: &str,
    plan: &BackupPlan,
    settings: &Settings,
) -> Result<()> {
    let accounts = Api::<ServiceAccount>::namespaced(client.clone(), namespace);
    let account = accounts.get_opt(WORKER).await?.with_context(|| {
        format!("missing ServiceAccount {namespace}/{WORKER}, install deploy/worker/rbac.yaml")
    })?;
    ensure!(
        account.metadata.deletion_timestamp.is_none(),
        "ServiceAccount {namespace}/{WORKER} is terminating"
    );
    let reviews = Api::<SubjectAccessReview>::all(client.clone());
    let mut review = SubjectAccessReview::default();
    review.spec.user = Some(format!("system:serviceaccount:{namespace}:{WORKER}"));
    review.spec.uid = account.uid();
    review.spec.groups = Some(vec![
        "system:authenticated".into(),
        "system:serviceaccounts".into(),
        format!("system:serviceaccounts:{namespace}"),
    ]);
    require_read(
        &reviews,
        &mut review,
        "kuberestic.io",
        "backupplans",
        namespace,
        &plan.name_any(),
    )
    .await?;
    if plan.spec.repository.needs_defaults() {
        require_read(
            &reviews,
            &mut review,
            "",
            "secrets",
            &settings.namespace,
            DEFAULTS,
        )
        .await?;
    }
    Ok(())
}

async fn require_read(
    reviews: &Api<SubjectAccessReview>,
    review: &mut SubjectAccessReview,
    group: &str,
    resource: &str,
    namespace: &str,
    name: &str,
) -> Result<()> {
    review.spec.resource_attributes = Some(ResourceAttributes {
        group: Some(group.into()),
        resource: Some(resource.into()),
        namespace: Some(namespace.into()),
        name: Some(name.into()),
        verb: Some("get".into()),
        ..ResourceAttributes::default()
    });
    let result = reviews
        .create(&PostParams::default(), review)
        .await
        .context("cannot review worker permissions")?;
    let status = result
        .status
        .context("missing worker permission review status")?;
    ensure!(
        status.allowed,
        "{WORKER} cannot get {resource} {namespace}/{name}, check the worker RoleBindings"
    );
    Ok(())
}
