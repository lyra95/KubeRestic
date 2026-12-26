use std::process::Command;

#[test]
fn invalid_configuration_exits_before_contacting_kubernetes() {
    for (name, value) in [
        ("POD_NAMESPACE", "invalid.namespace"),
        ("MANAGED_WORKER_NAMESPACES", "wordpress,,test"),
        ("MANAGED_WORKER_NAMESPACES", "kuberestic-system"),
        ("ROLLBACK_WORKER_NAMESPACES", "kube-system"),
        ("WORKER_IMAGE", "bad image"),
        ("LOCAL_REPOSITORY_ROOT", "/"),
        ("RCLONE_CONFIG_PATH", "relative"),
        ("WORKER_START_TIMEOUT", "0s"),
        ("TELEGRAM_EVENTS", "UnknownEvent"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_kuberestic"))
            .arg("controller")
            .env_remove("KUBERNETES_SERVICE_HOST")
            .env("KUBECONFIG", "missing-config")
            .env("POD_NAMESPACE", "kuberestic-system")
            .env("WORKER_IMAGE", "localhost/kuberestic:example")
            .env("LOCAL_REPOSITORY_ROOT", "/srv/backups")
            .env_remove("RCLONE_CONFIG_PATH")
            .env_remove("WORKER_START_TIMEOUT")
            .env_remove("TELEGRAM_EVENTS")
            .env(name, value)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(name), "{name}: {stderr}");
    }
}
