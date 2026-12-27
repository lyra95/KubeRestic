use serde::Deserialize;
use serde_json::{Value, json};
use test_support::{deploy, paths};

#[test]
fn cluster_roles_grant_no_secret_access() {
    let roles = deploy::cluster_roles().unwrap();
    for name in [
        "kuberestic-controller",
        "kuberestic-plan-controller",
        "kuberestic-worker",
    ] {
        assert!(
            roles
                .iter()
                .any(|role| role.metadata.name.as_deref() == Some(name)),
            "missing {name}"
        );
    }
    for role in roles {
        for rule in role.rules.unwrap() {
            for name in rule.resources.unwrap_or_default() {
                assert!(name != "secrets" && name != "*", "{:?}", role.metadata.name);
            }
        }
    }
}

#[test]
fn only_common_controller_permissions_are_cluster_wide() {
    let text = std::fs::read_to_string(paths::deploy().join("rbac.yaml")).unwrap();
    let resources: Vec<_> = serde_yaml_ng::Deserializer::from_str(&text)
        .map(|doc| Value::deserialize(doc).unwrap())
        .collect();
    let bindings: Vec<_> = resources
        .iter()
        .filter(|r| r["kind"] == "ClusterRoleBinding")
        .collect();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0]["roleRef"]["name"], "kuberestic-controller");
    let role = |name: &str| {
        resources
            .iter()
            .find(|r| r["kind"] == "ClusterRole" && r["metadata"]["name"] == name)
            .unwrap()
    };
    for rule in role("kuberestic-controller")["rules"].as_array().unwrap() {
        let resources = rule["resources"].as_array().unwrap();
        assert_eq!(resources.len(), 1);
        match resources[0].as_str().unwrap() {
            "backupplans" => assert_eq!(rule["verbs"], json!(["list", "watch"])),
            "nodes" => assert_eq!(rule["verbs"], json!(["get"])),
            "subjectaccessreviews" => assert_eq!(rule["verbs"], json!(["create"])),
            "validatingwebhookconfigurations" => {
                assert_eq!(rule["resourceNames"], json!(["kuberestic-controller"]));
                assert_eq!(rule["verbs"], json!(["get", "patch"]));
            }
            other => panic!("unexpected cluster-wide resource {other}"),
        }
    }
    let binding: Value = serde_yaml_ng::from_str(
        &std::fs::read_to_string(paths::deploy().join("plan/rbac.yaml")).unwrap(),
    )
    .unwrap();
    assert_eq!(binding["kind"], "RoleBinding");
    assert_eq!(binding["roleRef"]["kind"], "ClusterRole");
    assert_eq!(binding["roleRef"]["name"], "kuberestic-plan-controller");
    assert_eq!(
        binding["subjects"],
        json!([{"kind":"ServiceAccount","namespace":"kuberestic-system","name":"kuberestic-controller"}])
    );
    for rule in role("kuberestic-plan-controller")["rules"]
        .as_array()
        .unwrap()
    {
        for resource in rule["resources"].as_array().unwrap() {
            assert!(!matches!(
                resource.as_str().unwrap(),
                "deployments" | "statefulsets" | "rolebindings" | "roles" | "*"
            ));
        }
    }
}
