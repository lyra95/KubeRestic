use kuberestic_operator::BackupPlan;
use serde::Deserialize;
use serde_json::{Value, json};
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
        if let Some(quiesce) = &plan.spec.strategy.quiesce {
            assert_eq!(config.resources, ["backup-rbac.yaml", "backup.yaml"]);
            let text = std::fs::read_to_string(path.with_file_name("backup-rbac.yaml")).unwrap();
            let mut docs = serde_yaml_ng::Deserializer::from_str(&text);
            let role = Value::deserialize(docs.next().unwrap()).unwrap();
            let binding = Value::deserialize(docs.next().unwrap()).unwrap();
            assert!(docs.next().is_none());
            let target = &quiesce.scale_down;
            let resource = format!("{}s", json!(target.kind).as_str().unwrap().to_lowercase());
            assert_eq!(role["kind"], "Role");
            assert_eq!(
                role["rules"],
                json!([{"apiGroups":["apps"], "resources":[resource], "resourceNames":[target.name], "verbs":["get","patch"]}])
            );
            assert_eq!(binding["kind"], "RoleBinding");
            assert_eq!(binding["roleRef"]["kind"], "Role");
            assert_eq!(binding["roleRef"]["name"], role["metadata"]["name"]);
            assert_eq!(
                binding["subjects"],
                json!([{"kind":"ServiceAccount","namespace":"kuberestic-system","name":"kuberestic-controller"}])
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
