use crate::{BackupPlan, Settings};

#[must_use]
pub fn settings() -> Settings {
    Settings {
        managed_namespaces: std::collections::BTreeSet::new(),
        rollback_namespaces: std::collections::BTreeSet::new(),
        namespace: "kuberestic-system".into(),
        image: "localhost/kuberestic:0.1.0".into(),
        local_root: "/srv/backups".into(),
        rclone_path: "/etc/kuberestic/rclone.conf".into(),
    }
}

/// Load a plan with a stable identity for simulated API requests.
///
/// # Panics
/// Panics if the example is missing or invalid.
#[must_use]
pub fn example(path: &str) -> BackupPlan {
    let (config, mut p) = test_support::examples::load::<BackupPlan>(path).unwrap();
    p.metadata.namespace = Some(config.namespace);
    p.metadata.uid = Some("bb4d95fa-e4a3-11ec-8fea-0242ac120002".into());
    p.metadata.generation = Some(3);
    p.metadata.resource_version = Some("1".into());
    p
}

#[cfg(test)]
pub(crate) fn run() -> crate::api::Run {
    use crate::api::{Kind, Operation, Run, WorkloadRef};
    Run {
        operation: Operation::Backup,
        pod: "pod".into(),
        pod_uid: "worker".into(),
        workload: Some(WorkloadRef {
            kind: Kind::Deployment,
            name: "wordpress".into(),
            uid: "source".into(),
        }),
        staged: true,
        result: None,
        deadline: Some(300),
        aborted: false,
        next_restore_alert: None,
    }
}
