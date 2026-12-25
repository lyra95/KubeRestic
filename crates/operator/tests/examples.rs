use kuberestic::BackupPlan;
use test_support::{examples, paths};
use walkdir::WalkDir;

#[test]
fn examples_only_install_suspended_backup_plans() {
    let mut count = 0;
    for entry in WalkDir::new(paths::examples()) {
        let entry = entry.unwrap();
        if entry.file_name() != "backup.yaml" {
            continue;
        }
        let path = entry.path();
        let (config, plan) = examples::load::<BackupPlan>(path.parent().unwrap()).unwrap();
        assert_eq!(config.resources, ["backup.yaml"]);
        assert_ne!(config.namespace, "", "{}", path.display());
        assert!(plan.spec.suspend, "{}", path.display());
        count += 1;
    }
    assert!(count > 0);
}
