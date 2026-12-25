use crate::{
    api::{Operation, Retention},
    fixtures::example,
    worker::restic::{forget_args, restic_args},
};
use serde_json::Value;
use std::{fs, process::Command};
use tempfile::tempdir;

#[test]
fn maintenance_options_map_to_restic_flags() {
    let mut s = example("advanced/maintenance").spec;
    assert_eq!(
        restic_args(&s, Operation::Check, "", "").unwrap(),
        ["check", "--read-data"]
    );
    s.check.as_mut().unwrap().read_data_subset_percent = Some(20);
    assert_eq!(
        restic_args(&s, Operation::Check, "", "").unwrap(),
        ["check", "--read-data-subset=20%"]
    );
    s.check.as_mut().unwrap().read_data_subset_percent = None;
    assert_eq!(
        restic_args(&s, Operation::Check, "", "").unwrap(),
        ["check"]
    );
    assert_eq!(
        restic_args(&s, Operation::Prune, "", "").unwrap(),
        ["prune", "--max-unused=5%"]
    );
    assert!(forget_args(&Retention::default(), "tag").is_err());
}

#[test]
#[ignore = "requires restic on PATH"]
fn real_restic_round_trip() {
    let tmp = tempdir().unwrap();
    let invoke = |args: Vec<String>| {
        let out = Command::new("restic")
            .current_dir(tmp.path())
            .env("RESTIC_PASSWORD", "local-test-only")
            .env("RESTIC_REPOSITORY", tmp.path().join("repo"))
            .env("RESTIC_CACHE_DIR", tmp.path().join("cache"))
            .args(args)
            .output()
            .expect("restic must be on PATH");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    fs::create_dir(tmp.path().join("source")).unwrap();
    fs::write(tmp.path().join("source/entry"), "original").unwrap();
    invoke(vec!["init".into()]);
    invoke(vec![
        "backup".into(),
        "--host".into(),
        "backrest".into(),
        "source".into(),
    ]);
    let s = example("advanced/maintenance").spec;
    let tag = "backup-plan=demo/maintenance";
    for (hour, content) in [(10, "first"), (11, "middle"), (12, "latest")] {
        fs::write(tmp.path().join("source/entry"), content).unwrap();
        let mut args = restic_args(&s, Operation::Backup, tag, "source").unwrap();
        args.extend(["--time".into(), format!("2025-02-11 {hour}:00:00")]);
        invoke(args);
    }
    invoke(forget_args(s.retention.as_ref().unwrap(), tag).unwrap());
    invoke(restic_args(&s, Operation::Prune, tag, "").unwrap());
    invoke(restic_args(&s, Operation::Check, tag, "").unwrap());
    let snapshots: Vec<Value> =
        serde_json::from_slice(&invoke(vec!["snapshots".into(), "--json".into()])).unwrap();
    assert!(snapshots.iter().any(|s| s["hostname"] == "backrest"));
    assert_eq!(
        snapshots
            .iter()
            .filter(|s| s["hostname"] == "kuberestic")
            .count(),
        2
    );
    assert!(!snapshots.iter().any(
        |s| s["hostname"] == "kuberestic" && s["time"].as_str().unwrap().contains("T11:00:00")
    ));
    invoke(
        [
            "restore", "latest", "--tag", tag, "--verify", "--target", "restored",
        ]
        .map(String::from)
        .to_vec(),
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("restored/source/entry")).unwrap(),
        "latest"
    );
}
