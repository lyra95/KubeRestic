use anyhow::{Result, ensure};
use clap::Args;
use k8s_openapi::{
    api::{
        core::v1::ServiceAccount,
        rbac::v1::{RoleBinding, RoleRef, Subject},
    },
    apimachinery::pkg::apis::meta::v1::ObjectMeta,
};
use kuberestic_api::{
    CONTROLLER, DEFAULT_NAMESPACE, PLAN_CONTROLLER, WORKER,
    validation::{check_namespace, valid_namespace},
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

    pub fn namespace_rbac(&self) -> Result<String> {
        self.validate()?;
        let account = ServiceAccount {
            metadata: self.metadata(WORKER),
            ..ServiceAccount::default()
        };
        let worker = self.binding("ClusterRole", WORKER, WORKER, self.namespace.clone());
        let controller = self.binding(
            "ClusterRole",
            PLAN_CONTROLLER,
            CONTROLLER,
            Some(self.controller_namespace.clone()),
        );
        Ok(format!(
            "{}---\n{}---\n{}",
            serde_yaml_ng::to_string(&account)?,
            serde_yaml_ng::to_string(&worker)?,
            serde_yaml_ng::to_string(&controller)?
        ))
    }
}
