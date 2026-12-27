use kuberestic_operator::BackupPlan;
use test_support::{examples, paths};
use walkdir::WalkDir;

#[test]
fn examples_install_active_backup_plans() {
    let mut count = 0;
    for entry in WalkDir::new(paths::examples()) {
        let entry = entry.unwrap();
        if entry.file_name() != "backup.yaml" {
            continue;
        }
        let path = entry.path();
        let (config, plan) = examples::load::<BackupPlan>(path.parent().unwrap()).unwrap();
        if plan.spec.strategy.quiesce.is_some() {
            assert_eq!(
                config.resources,
                ["backup-rbac.generated.yaml", "backup.yaml"]
            );
        } else {
            assert_eq!(config.resources, ["backup.yaml"]);
        }
        assert_ne!(config.namespace, "", "{}", path.display());
        assert!(!plan.spec.suspend, "{}", path.display());
        count += 1;
    }
    assert!(count > 0);
}
