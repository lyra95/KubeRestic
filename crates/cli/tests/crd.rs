use kube::CustomResourceExt;
use kuberestic_api::BackupPlan;
use std::{fs, process::Command};
use test_support::paths;

#[test]
fn backup_plans_do_not_configure_notifications() {
    for version in BackupPlan::crd().spec.versions {
        let schema = version.schema.unwrap().open_api_v3_schema.unwrap();
        let properties = schema.properties.unwrap();
        let fields = properties["spec"].properties.as_ref().unwrap();
        assert!(!fields.contains_key("notifications"));
    }
}

#[test]
fn checked_in_crd_matches_generator() {
    let generated = Command::new(env!("CARGO_BIN_EXE_kuberestic"))
        .args(["generate", "crd"])
        .output()
        .unwrap();
    assert!(
        generated.status.success(),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let path = paths::crd();
    let checked_in = fs::read(&path).unwrap();
    assert!(
        generated.stdout == checked_in,
        "{} is stale. Run `make crd`.",
        path.display()
    );
}
