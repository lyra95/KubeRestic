use crate::{
    api::{ConfigFile, Password, Repository, RepositoryBackend, SecretKey, SharedPassword},
    fixtures::{example, settings},
};

#[test]
fn plans_cannot_target_system_namespaces_or_qualified_names() {
    let cfg = settings();
    let mut p = example("advanced/deployment");
    for ns in ["kube-system", "kube-public", "kuberestic-system"] {
        p.metadata.namespace = Some(ns.into());
        assert!(cfg.check(&p).is_err());
    }
    p.metadata.namespace = Some("wordpress".into());
    p.spec.strategy.quiesce.as_mut().unwrap().scale_down.name = "other/app".into();
    assert!(cfg.check(&p).is_err());
    p.spec.strategy.quiesce.as_mut().unwrap().scale_down.name = "app-1.web".into();
    cfg.check(&p).unwrap();
}

fn remote_config(repo: &mut Repository) -> &mut ConfigFile {
    let RepositoryBackend::Rclone { config, .. } = &mut repo.backend else {
        panic!()
    };
    config
}

#[test]
fn rejects_unsafe_repository_paths_and_invalid_secret_references() {
    let mut p = example("advanced/deployment");
    let cfg = settings();
    *remote_config(&mut p.spec.repository) = ConfigFile::HostPath("/etc/passwd".into());
    assert!(cfg.check(&p).is_err());
    *remote_config(&mut p.spec.repository) = ConfigFile::SecretRef(SecretKey {
        name: "backup-rclone".into(),
        key: "rclone.conf".into(),
    });
    cfg.check(&p).unwrap();
    p.spec.repository.password = Password::SecretRef(SecretKey {
        name: "other".into(),
        key: "password".into(),
    });
    cfg.check(&p).unwrap();
    let Password::SecretRef(secret) = &mut p.spec.repository.password else {
        panic!()
    };
    secret.name = "other/secret".into();
    assert!(cfg.check(&p).is_err());
    p.spec.repository.password = Password::Shared(SharedPassword);
    let RepositoryBackend::Rclone { path, .. } = &mut p.spec.repository.backend else {
        panic!()
    };
    *path = "../private".into();
    assert!(cfg.check(&p).is_err());
}

#[test]
fn schedules_require_case_sensitive_iana_names() {
    let cfg = settings();
    let mut plan = example("advanced/deployment");
    for name in ["Etc/UTC", "UTC", "Asia/Seoul", "America/New_York"] {
        plan.spec.time_zone = name.into();
        cfg.check(&plan).unwrap();
    }
    for name in ["asia/seoul", "Etc/Unknown", "Invalid/Zone", "+09:00", ""] {
        plan.spec.time_zone = name.into();
        assert!(cfg.check(&plan).is_err(), "{name}");
    }
}

#[test]
fn downtime_accepts_one_second_through_twenty_four_hours() {
    use std::time::Duration;

    let mut strategy = example("advanced/deployment").spec.strategy;
    let mut parse = |value: &str| {
        strategy.quiesce.as_mut().unwrap().scale_down.max_downtime = value.into();
        strategy.downtime()
    };
    for (value, seconds) in [
        ("1s", 1),
        ("5m", 300),
        ("1h30m", 5400),
        ("24h", 86400),
        ("1d", 86400),
    ] {
        assert_eq!(
            parse(value).unwrap(),
            Some(Duration::from_secs(seconds)),
            "{value}"
        );
    }
    for value in ["", "5", "-1s", "999ms", "24h1s", "invalid"] {
        assert!(parse(value).is_err(), "{value}");
    }
}

#[test]
fn controller_rejects_invalid_installation_settings() {
    let mut cfg = settings();
    cfg.validate().unwrap();
    for ns in ["", "a.b", "-demo", "DEMO"] {
        cfg.namespace = ns.into();
        assert!(cfg.validate().is_err());
    }
    let mut cfg = settings();
    for image in ["", "no spaces", "repo:", "https://example.com/app"] {
        cfg.image = image.into();
        assert!(cfg.validate().is_err());
    }
    let mut cfg = settings();
    cfg.image = "registry.example.com:5000/org/worker:v1".into();
    cfg.rclone_path.clear();
    cfg.validate().unwrap();
    for path in [
        "",
        "/",
        "relative",
        "/dir/",
        "/dir//file",
        "/dir/../file",
        "/./file",
    ] {
        cfg.local_root = path.into();
        assert!(cfg.validate().is_err());
    }
    let mut cfg = settings();
    cfg.rclone_path = "relative".into();
    assert!(cfg.validate().is_err());
}
