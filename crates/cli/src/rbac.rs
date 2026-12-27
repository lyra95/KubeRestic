use anyhow::{Context, Result, ensure};
use clap::Args;
use k8s_openapi::{
    api::{
        core::v1::ServiceAccount,
        rbac::v1::{PolicyRule, Role, RoleBinding, RoleRef, Subject},
    },
    apimachinery::pkg::apis::meta::v1::ObjectMeta,
};
use kube::Resource;
use kuberestic_api::{
    BackupPlan, CONTROLLER, DEFAULT_NAMESPACE, Kind, PLAN_CONTROLLER, WORKER,
    validation::{check_namespace, valid_name, valid_namespace},
};

#[derive(Args)]
pub struct Scope {
    /// Omit to inherit the plan or deployment namespace.
    #[arg(short, long)]
    namespace: Option<String>,
    /// Namespace where the controller `ServiceAccount` runs.
    #[arg(long, default_value = DEFAULT_NAMESPACE)]
    controller_namespace: String,
}

impl Scope {
    fn validate(&self) -> Result<()> {
        ensure!(
            valid_namespace(&self.controller_namespace),
            "invalid controller namespace"
        );
        if let Some(ns) = &self.namespace {
            check_namespace(ns, &self.controller_namespace)?;
        }
        Ok(())
    }

    fn metadata(&self, name: &str) -> ObjectMeta {
        ObjectMeta {
            name: Some(name.into()),
            namespace: self.namespace.clone(),
            ..ObjectMeta::default()
        }
    }

    fn binding(
        &self,
        kind: &str,
        name: &str,
        account: &str,
        namespace: Option<String>,
    ) -> RoleBinding {
        RoleBinding {
            metadata: self.metadata(name),
            role_ref: RoleRef {
                api_group: Some("rbac.authorization.k8s.io".into()),
                kind: kind.into(),
                name: name.into(),
            },
            subjects: Some(vec![Subject {
                kind: "ServiceAccount".into(),
                name: account.into(),
                namespace,
                ..Subject::default()
            }]),
        }
    }

    fn controller_binding(&self, kind: &str, name: &str) -> RoleBinding {
        self.binding(
            kind,
            name,
            CONTROLLER,
            Some(self.controller_namespace.clone()),
        )
    }

    pub fn plan_rbac(mut self, input: &[u8]) -> Result<String> {
        let plan = parse_plan(input)?;
        if let Some(ns) = plan.metadata.namespace {
            ensure!(
                self.namespace
                    .as_ref()
                    .is_none_or(|selected| selected == &ns),
                "--namespace conflicts with metadata.namespace"
            );
            self.namespace = Some(ns);
        }
        self.validate()?;
        let plan_name = plan.metadata.name.context("missing metadata.name")?;
        ensure!(valid_name(&plan_name), "invalid metadata.name");
        plan.spec.validate()?;
        let Some(quiesce) = plan.spec.strategy.quiesce else {
            return Ok(String::new());
        };
        let target = quiesce.scale_down;
        let resource = match target.kind {
            Kind::Deployment => "deployments",
            Kind::StatefulSet => "statefulsets",
        };
        let name = format!("kuberestic-quiesce-{plan_name}");
        let role = Role {
            metadata: self.metadata(&name),
            rules: Some(vec![PolicyRule {
                api_groups: Some(vec!["apps".into()]),
                resources: Some(vec![resource.into()]),
                resource_names: Some(vec![target.name]),
                verbs: vec!["get".into(), "patch".into()],
                ..PolicyRule::default()
            }]),
        };
        let binding = self.controller_binding("Role", &name);
        Ok(format!(
            "{}---\n{}",
            serde_yaml_ng::to_string(&role)?,
            serde_yaml_ng::to_string(&binding)?
        ))
    }

    pub fn namespace_rbac(&self) -> Result<String> {
        self.validate()?;
        let account = ServiceAccount {
            metadata: self.metadata(WORKER),
            ..ServiceAccount::default()
        };
        let worker = self.binding("ClusterRole", WORKER, WORKER, self.namespace.clone());
        let controller = self.controller_binding("ClusterRole", PLAN_CONTROLLER);
        Ok(format!(
            "{}---\n{}---\n{}",
            serde_yaml_ng::to_string(&account)?,
            serde_yaml_ng::to_string(&worker)?,
            serde_yaml_ng::to_string(&controller)?
        ))
    }
}

fn parse_plan(input: &[u8]) -> Result<BackupPlan> {
    // Reject duplicate keys before decoding the externally tagged API enums as mappings.
    let yaml: serde_yaml_ng::Value = serde_yaml_ng::from_slice(input).map_err(|error| {
        error.location().map_or_else(
            || anyhow::anyhow!("expected a single YAML document"),
            |pos| {
                anyhow::anyhow!(
                    "invalid YAML at line {}, column {}",
                    pos.line(),
                    pos.column()
                )
            },
        )
    })?;
    let value = serde_json::to_value(yaml).context("expected a YAML mapping")?;
    ensure!(
        value["apiVersion"] == BackupPlan::api_version(&()).as_ref(),
        "expected apiVersion {}",
        BackupPlan::api_version(&())
    );
    ensure!(
        value["kind"] == BackupPlan::kind(&()).as_ref(),
        "expected kind BackupPlan"
    );
    serde_path_to_error::deserialize(value)
        .map_err(|err| anyhow::anyhow!("invalid BackupPlan field {}", err.path()))
}
