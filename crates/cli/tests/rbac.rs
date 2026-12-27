use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, process::Command};
use tempfile::tempdir;

fn generate(kind: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kuberestic"));
    cmd.args(["generate", kind])
        .env("KUBECONFIG", "missing-config");
    cmd
}

fn documents(bytes: &[u8]) -> Result<Vec<Value>, serde_yaml_ng::Error> {
    serde_yaml_ng::Deserializer::from_slice(bytes)
        .map(Value::deserialize)
        .collect()
}

#[test]
fn namespace_grants_keep_controller_and_worker_in_their_own_namespaces() {
    for namespace in [None, Some("demo")] {
        let mut cmd = generate("namespace-rbac");
        if let Some(ns) = namespace {
            cmd.args(["-n", ns]);
        }
        let result = cmd
            .args(["--controller-namespace", "operators"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let docs = documents(&result.stdout).unwrap();
        assert_eq!(docs.len(), 3);
        for doc in &docs {
            assert_eq!(doc["metadata"]["namespace"], json!(namespace));
        }
        assert_eq!(docs[0]["kind"], "ServiceAccount");
        assert_eq!(docs[0]["metadata"]["name"], "kuberestic-worker");
        assert_eq!(docs[1]["subjects"][0]["namespace"], json!(namespace));
        assert_eq!(docs[1]["roleRef"]["name"], "kuberestic-worker");
        assert_eq!(docs[2]["subjects"][0]["namespace"], "operators");
        assert_eq!(docs[2]["roleRef"]["name"], "kuberestic-plan-controller");
    }
}

#[test]
fn check_never_writes_and_generation_protects_existing_files() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("output.yaml");
    let run = |args: &[&str]| {
        generate("namespace-rbac")
            .args(args)
            .arg("-o")
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(!run(&["--check"]));
    assert!(!path.exists());
    for ns in ["kube-system", "kuberestic-system", "invalid.name", ""] {
        assert!(!run(&["-n", ns]));
        assert!(!path.exists());
    }
    assert!(run(&[]));
    let initial = fs::read(&path).unwrap();
    assert!(run(&["--check"]));
    assert!(!run(&["--check", "-n", "new"]));
    assert_eq!(fs::read(&path).unwrap(), initial);
    assert!(run(&["-n", "new"]));
    assert_ne!(fs::read(&path).unwrap(), initial);
    fs::write(&path, "manual").unwrap();
    assert!(!run(&[]));
    assert_eq!(fs::read(&path).unwrap(), b"manual");
}
