use crate::{
    Settings,
    api::{BackupPlan, Password},
};
use anyhow::{Context, Result, ensure};
use k8s_openapi::{
    api::{
        authorization::v1::{ResourceAttributes, SubjectAccessReview},
        core::v1::ServiceAccount,
        rbac::v1::{ClusterRole, PolicyRule, RoleBinding, RoleRef, Subject},
    },
    apimachinery::pkg::apis::meta::v1::ObjectMeta,
};
use kube::{Api, Client, Resource, ResourceExt, api::PostParams};

pub const WORKER: &str = "kuberestic-worker";
pub const SHARED_PASSWORD_SECRET: &str = "kuberestic-credentials";

fn managed_name(plan: &BackupPlan) -> Result<String> {
    let name = format!("{WORKER}.{}", plan.name_any());
    ensure!(
        crate::source::valid_name(&name),
        "invalid managed worker name {name}"
    );
    Ok(name)
}

// A cancelled hook belongs to the account selected before a policy change.
pub fn active_identity(plan: &BackupPlan) -> Result<String> {
    if plan.status.as_ref().is_some_and(|s| s.managed_worker) {
        return managed_name(plan);
    }
    Ok(WORKER.into())
}

pub fn identity(settings: &Settings, plan: &BackupPlan) -> Result<String> {
    let ns = plan.namespace().context("missing namespace")?;
    if settings.managed_namespaces.contains(&ns) {
        return managed_name(plan);
    }
    ensure!(
        !plan.status.as_ref().is_some_and(|s| s.managed_worker)
            || settings.rollback_namespaces.contains(&ns),
        "managed worker access withdrawn for {ns}, explicit rollback required"
    );
    Ok(WORKER.into())
}

pub async fn check_role(client: &Client) -> Result<()> {
    let role = Api::<ClusterRole>::all(client.clone())
        .get(WORKER)
        .await
        .context("cannot inspect worker ClusterRole")?;
    let expected = PolicyRule {
        api_groups: Some(vec!["kuberestic.io".into()]),
        resources: Some(vec!["backupplans".into()]),
        verbs: vec!["get".into()],
        ..PolicyRule::default()
    };
    ensure!(
        role.metadata.deletion_timestamp.is_none()
            && role.aggregation_rule.is_none()
            && role.rules.as_deref() == Some(&[expected]),
        "unexpected {WORKER} ClusterRole rules"
    );
    Ok(())
}

pub struct Provision {
    accounts: Api<ServiceAccount>,
    bindings: Api<RoleBinding>,
    account: Option<ServiceAccount>,
    binding: Option<RoleBinding>,
}

impl Provision {
    async fn create(&self, params: &PostParams) -> Result<()> {
        if let Some(account) = &self.account {
            let created = self
                .accounts
                .create(params, account)
                .await
                .context("create worker ServiceAccount")?;
            check_account(&created, account)?;
        }
        if let Some(binding) = &self.binding {
            let created = self
                .bindings
                .create(params, binding)
                .await
                .context("create worker RoleBinding")?;
            check_binding(&created, binding)?;
        }
        Ok(())
    }

    pub async fn apply(self) -> Result<()> {
        // On conflict, stop here. The next reconciliation checks the winner before continuing.
        self.create(&PostParams::default()).await
    }
}

fn desired(plan: &BackupPlan, ns: &str, name: &str) -> Result<(ServiceAccount, RoleBinding)> {
    let mut owner = plan.controller_owner_ref(&()).context("missing plan UID")?;
    owner.block_owner_deletion = None;
    let metadata = ObjectMeta {
        namespace: Some(ns.into()),
        name: Some(name.into()),
        owner_references: Some(vec![owner]),
        ..ObjectMeta::default()
    };
    let account = ServiceAccount {
        metadata: metadata.clone(),
        automount_service_account_token: Some(false),
        ..ServiceAccount::default()
    };
    let binding = RoleBinding {
        metadata,
        role_ref: RoleRef {
            api_group: Some("rbac.authorization.k8s.io".into()),
            kind: "ClusterRole".into(),
            name: WORKER.into(),
        },
        subjects: Some(vec![Subject {
            kind: "ServiceAccount".into(),
            name: name.into(),
            namespace: Some(ns.into()),
            ..Subject::default()
        }]),
    };
    Ok((account, binding))
}

fn check_account(actual: &ServiceAccount, desired: &ServiceAccount) -> Result<()> {
    ensure!(
        actual.metadata.deletion_timestamp.is_none()
            && actual.metadata.owner_references == desired.metadata.owner_references
            && actual.automount_service_account_token == Some(false)
            && actual.image_pull_secrets.is_none()
            && actual.secrets.is_none(),
        "unexpected worker ServiceAccount {}",
        desired.name_any()
    );
    Ok(())
}

fn check_binding(actual: &RoleBinding, desired: &RoleBinding) -> Result<()> {
    ensure!(
        actual.metadata.deletion_timestamp.is_none()
            && actual.metadata.owner_references == desired.metadata.owner_references
            && actual.role_ref == desired.role_ref
            && actual.subjects == desired.subjects,
        "unexpected worker RoleBinding {}",
        desired.name_any()
    );
    Ok(())
}

async fn inspect(
    client: &Client,
    settings: &Settings,
    plan: &BackupPlan,
) -> Result<Option<Provision>> {
    let ns = plan.namespace().context("missing namespace")?;
    let name = identity(settings, plan)?;
    let accounts = Api::<ServiceAccount>::namespaced(client.clone(), &ns);
    let account = accounts.get_opt(&name).await?;
    let mut review = SubjectAccessReview::default();
    review.spec.user = Some(format!("system:serviceaccount:{ns}:{name}"));
    review.spec.uid = account.as_ref().and_then(ResourceExt::uid);
    review.spec.groups = Some(vec![
        "system:authenticated".into(),
        "system:serviceaccounts".into(),
        format!("system:serviceaccounts:{ns}"),
    ]);
    let reviews = Api::<SubjectAccessReview>::all(client.clone());
    let mut missing = None;
    if name == WORKER {
        let account = account.with_context(|| {
            format!("missing ServiceAccount {ns}/{WORKER}, install deploy/worker/rbac.yaml")
        })?;
        ensure!(
            account.metadata.deletion_timestamp.is_none(),
            "ServiceAccount {ns}/{WORKER} is terminating"
        );
    } else {
        check_role(client).await?;
        let (expected_account, expected_binding) = desired(plan, &ns, &name)?;
        let bindings = Api::<RoleBinding>::namespaced(client.clone(), &ns);
        let binding = bindings.get_opt(&name).await?;
        if let Some(actual) = &account {
            check_account(actual, &expected_account)?;
        }
        if let Some(actual) = &binding {
            check_binding(actual, &expected_binding)?;
        }
        if account.is_none() || binding.is_none() {
            missing = Some(Provision {
                accounts,
                bindings,
                account: account.is_none().then_some(expected_account),
                binding: binding.is_none().then_some(expected_binding),
            });
        }
    }
    if missing.as_ref().is_none_or(|m| m.binding.is_none()) {
        require_read(
            &reviews,
            &mut review,
            "kuberestic.io",
            "backupplans",
            &ns,
            &plan.name_any(),
        )
        .await?;
    }
    if matches!(plan.spec.repository.password, Password::Shared(_)) {
        require_read(
            &reviews,
            &mut review,
            "",
            "secrets",
            &settings.namespace,
            SHARED_PASSWORD_SECRET,
        )
        .await?;
    }
    Ok(missing)
}

pub async fn preflight(
    client: &Client,
    settings: &Settings,
    plan: &BackupPlan,
) -> Result<Option<Provision>> {
    let missing = inspect(client, settings, plan).await?;
    if let Some(objects) = &missing {
        objects
            .create(&PostParams {
                dry_run: true,
                ..PostParams::default()
            })
            .await?;
    }
    Ok(missing)
}

pub async fn verify(client: &Client, settings: &Settings, plan: &BackupPlan) -> Result<()> {
    ensure!(
        inspect(client, settings, plan).await?.is_none(),
        "managed worker access missing"
    );
    Ok(())
}

pub async fn verify_provisioned(
    client: &Client,
    settings: &Settings,
    plan: &BackupPlan,
) -> Result<()> {
    // Only retry authorization denials while the authorizer observes a new binding.
    for delay in [100, 300, 900] {
        match verify(client, settings, plan).await {
            Err(error) if error.is::<ReadDenied>() => {
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }
            outcome => return outcome,
        }
    }
    verify(client, settings, plan).await
}

#[derive(Debug)]
struct ReadDenied(String);

impl std::fmt::Display for ReadDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReadDenied {}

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
        ReadDenied(format!(
            "{} cannot get {resource} {namespace}/{name}, check the worker RoleBindings",
            review
                .spec
                .user
                .as_deref()
                .context("missing worker identity")?
        ))
    );
    Ok(())
}
