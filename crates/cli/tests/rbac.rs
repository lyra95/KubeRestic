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
        for doc in &docs[1..] {
            assert_eq!(doc["kind"], "RoleBinding");
            assert_eq!(doc["roleRef"]["kind"], "ClusterRole");
        }
        assert_eq!(docs[1]["subjects"][0]["name"], "kuberestic-worker");
        assert_eq!(docs[2]["subjects"][0]["name"], "kuberestic-controller");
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

const PLAN: &str = include_str!("../../../examples/advanced/deployment/backup.yaml");

#[test]
fn plan_grants_only_the_selected_workload_in_the_resolved_namespace() {
    let dir = tempdir().unwrap();
    let plan = dir.path().join("backup.yaml");
    for (kind, resource) in [
        ("Deployment", "deployments"),
        ("StatefulSet", "statefulsets"),
    ] {
        let input = PLAN
            .replacen("name: wordpress", "name: nightly", 1)
            .replace("Deployment", kind);
        for (ns, flag, expected) in [
            (None, None, None),
            (Some("demo"), None, Some("demo")),
            (None, Some("demo"), Some("demo")),
            (Some("demo"), Some("demo"), Some("demo")),
        ] {
            let mut cmd = generate("plan-rbac");
            if let Some(n) = flag {
                cmd.args(["-n", n]);
            }
            let manifest = ns.map_or_else(
                || input.clone(),
                |n| input.replace("metadata:", &format!("metadata:\n  namespace: {n}")),
            );
            fs::write(&plan, manifest).unwrap();
            let result = cmd.arg("-f").arg(&plan).output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let docs = documents(&result.stdout).unwrap();
            assert_eq!(docs.len(), 2);
            for doc in &docs {
                assert_eq!(doc["metadata"]["namespace"], json!(expected));
                assert_eq!(doc["metadata"]["name"], "kuberestic-quiesce-nightly");
            }
            assert_eq!(
                docs[0]["rules"],
                json!([{"apiGroups":["apps"],"resources":[resource],"resourceNames":["wordpress"],"verbs":["get","patch"]}])
            );
            assert_eq!(docs[0]["kind"], "Role");
            assert_eq!(docs[1]["kind"], "RoleBinding");
            assert_eq!(docs[1]["roleRef"]["kind"], "Role");
            assert_eq!(docs[1]["subjects"][0]["name"], "kuberestic-controller");
            assert_eq!(docs[1]["roleRef"]["name"], docs[0]["metadata"]["name"]);
            assert_eq!(docs[1]["subjects"][0]["namespace"], "kuberestic-system");
        }
    }
}

#[test]
fn invalid_plan_never_replaces_generated_permissions() {
    let dir = tempdir().unwrap();
    let plan = dir.path().join("plan.yaml");
    let output = dir.path().join("grants.yaml");
    let run = || {
        generate("plan-rbac")
            .args(["-n", "demo", "-f"])
            .arg(&plan)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap()
    };
    fs::write(&plan, PLAN).unwrap();
    assert!(run().status.success());
    let original = fs::read(&output).unwrap();
    for invalid in [
        "bad: [".to_owned(),
        format!("{PLAN}\n---\n{PLAN}"),
        PLAN.replace("metadata:", "metadata:\n  namespace: other"),
        PLAN.replace("v1alpha1", "v99"),
        PLAN.replace("kind: BackupPlan", "kind: Service"),
        PLAN.replace("name: wordpress", "name: bad/name"),
        PLAN.replace(
            "kind: Deployment",
            "kind: Deployment\n        kind: StatefulSet",
        ),
        PLAN.replace("kind: Deployment", "kind: private-value"),
        PLAN.replace("passwordSecretRef:", "unknown:"),
        PLAN.replace("10m", "0s"),
    ] {
        fs::write(&plan, invalid).unwrap();
        let result = run();
        assert!(!result.status.success());
        assert_eq!(result.stdout, b"");
        assert!(!String::from_utf8_lossy(&result.stderr).contains("private-value"));
        assert_eq!(fs::read(&output).unwrap(), original);
    }
}

#[test]
fn live_plan_clears_obsolete_grants_and_emits_only_a_diagnostic() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("rbac.yaml");
    let live = test_support::paths::examples().join("basic/backup.yaml");
    let run = || {
        let mut cmd = generate("plan-rbac");
        cmd.arg("-f").arg(&live);
        cmd
    };
    let result = run().output().unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"");
    assert!(String::from_utf8_lossy(&result.stderr).contains("No workload RBAC required"));
    fs::write(
        &path,
        b"# Generated by KubeRestic. Do not edit manually.\nold",
    )
    .unwrap();
    assert!(
        !run()
            .args(["--check", "-o"])
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        run()
            .arg("-o")
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read(&path).unwrap(), b"");
    assert!(
        run()
            .args(["--check", "-o"])
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    );
}
