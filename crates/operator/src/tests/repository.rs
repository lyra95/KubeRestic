use crate::{
    api::{Operation, Password, Repository, RepositoryBackend, SharedPassword, Source},
    controller::jobs::cronjob,
    fixtures::{example, settings},
    source::{Resolved, repositories_overlap},
};
use serde_json::json;

#[test]
fn password_requires_explicit_shared_access_or_one_secret() {
    let mut repo = json!({"persistentVolumeClaim":{"claimName":"backups"}});
    assert!(serde_json::from_value::<Repository>(repo.clone()).is_err());
    let secret = json!({"name":"backup","key":"password"});
    for password in [
        json!(null),
        json!({}),
        json!({"shared":false}),
        json!({"shared":"true"}),
        json!({"shared":true,"secretRef":secret}),
        json!({"secretRef":{"name":"backup"}}),
    ] {
        repo["password"] = password;
        assert!(serde_json::from_value::<Repository>(repo.clone()).is_err());
    }
    for password in [json!({"shared":true}), json!({"secretRef":secret})] {
        repo["password"] = password;
        let parsed = serde_json::from_value::<Repository>(repo.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(parsed.password).unwrap(),
            repo["password"]
        );
    }
}

#[test]
fn exactly_one_backend_is_required() {
    for mut invalid in [
        json!({}),
        json!({"uri":"/srv/backups/demo/archive"}),
        json!({
            "persistentVolumeClaim": {"claimName":"backups"},
            "rclone": {"remote":"offsite","path":"backups","config":{"hostPath":"/etc/rclone.conf"}}
        }),
    ] {
        invalid["password"] = json!({"shared":true});
        assert!(serde_json::from_value::<Repository>(invalid).is_err());
    }
}

#[test]
fn rclone_requires_exactly_one_config_source() {
    let mut repo =
        json!({"password":{"shared":true},"rclone":{"remote":"offsite","path":"archive"}});
    assert!(serde_json::from_value::<Repository>(repo.clone()).is_err());
    for config in [
        json!(null),
        json!({}),
        json!({"shared":true}),
        json!({"hostPath":"/etc/rclone.conf","secretRef":{"name":"backup","key":"config"}}),
    ] {
        repo["rclone"]["config"] = config;
        assert!(serde_json::from_value::<Repository>(repo.clone()).is_err());
    }
}

#[test]
fn repository_node_must_match_the_source_node() {
    let mut plan = example("basic");
    let Source::HostPath { node_name, .. } = &mut plan.spec.source else {
        panic!()
    };
    *node_name = "worker-2".into();
    assert!(settings().check(&plan).is_err());
}

fn claim(path: Option<&str>) -> RepositoryBackend {
    RepositoryBackend::PersistentVolumeClaim {
        claim_name: "backups".into(),
        sub_path: path.map(str::to_owned),
    }
}

#[test]
fn repository_claim_is_separate_and_paths_are_relative() {
    let mut p = example("advanced/pvc-repository");
    for path in ["", "..", "archive/../data", "/absolute", "a//b"] {
        p.spec.repository.backend = claim(Some(path));
        assert!(settings().check(&p).is_err());
    }
    p.spec.repository.backend = claim(None);
    settings().check(&p).unwrap();
    p.spec.source = Source::PersistentVolumeClaim {
        claim_name: "backups".into(),
    };
    assert!(settings().check(&p).is_err());
    let mut staged = example("advanced/statefulset");
    staged.spec.repository.backend = claim(None);
    staged.spec.strategy.staging.as_mut().unwrap().volume = Some(
        serde_json::from_value(json!({"persistentVolumeClaim":{"claimName":"backups"}})).unwrap(),
    );
    assert!(settings().check(&staged).is_err());
}

#[test]
fn claims_can_share_disjoint_subdirectories() {
    let mut a = example("advanced/pvc-repository");
    a.spec.repository.backend = claim(Some("a/b"));
    let mut b = a.clone();
    for path in [None, Some("a"), Some("a/b"), Some("a/b/c")] {
        b.spec.repository.backend = claim(path);
        assert!(repositories_overlap(&a, &b));
    }
    b.metadata.namespace = Some("other".into());
    assert!(!repositories_overlap(&a, &b));
    b.metadata.namespace.clone_from(&a.metadata.namespace);
    b.spec.repository.backend = claim(Some("a/b2"));
    assert!(!repositories_overlap(&a, &b));
}

#[test]
fn all_operations_mount_the_same_repository_subdirectory() {
    let mut p = example("advanced/maintenance");
    p.spec.repository.backend = claim(Some("archive"));
    let source = Resolved {
        uid: "hostpath".into(),
        workload: None,
    };
    for (op, schedule) in p.spec.schedules() {
        let (_, job) = cronjob(&settings(), &p, &source, op, schedule).unwrap();
        let pod = &job["spec"]["jobTemplate"]["spec"]["template"]["spec"];
        let mount = json!({"name":"repository","mountPath":"/repository","subPath":"archive"});
        assert!(
            pod["containers"][0]["volumeMounts"]
                .as_array()
                .unwrap()
                .contains(&mount)
        );
        if op == Operation::Backup {
            assert!(
                pod["initContainers"][0]["volumeMounts"]
                    .as_array()
                    .unwrap()
                    .contains(&mount)
            );
        }
    }
}

#[test]
fn host_repository_pins_a_pvc_source_to_its_node() {
    let mut plan = example("basic");
    plan.spec.source = Source::PersistentVolumeClaim {
        claim_name: "website".into(),
    };
    let source = Resolved {
        uid: "website-uid".into(),
        workload: None,
    };
    let (_, job) = cronjob(
        &settings(),
        &plan,
        &source,
        Operation::Backup,
        &plan.spec.schedule,
    )
    .unwrap();
    let pod = &job["spec"]["jobTemplate"]["spec"]["template"]["spec"];
    let affinity =
        &pod["affinity"]["nodeAffinity"]["requiredDuringSchedulingIgnoredDuringExecution"];
    assert_eq!(
        affinity["nodeSelectorTerms"][0]["matchFields"][0],
        json!({
            "key": "metadata.name",
            "operator": "In",
            "values": ["worker-1"]
        })
    );
}

#[test]
fn rclone_uses_remote_and_relative_path_without_changing_credentials() {
    let plan = example("advanced/remote-storage");
    let mut other = plan.clone();
    other.spec.repository.password = Password::Shared(SharedPassword);
    let RepositoryBackend::Rclone { config, .. } = &mut other.spec.repository.backend else {
        panic!()
    };
    *config = crate::api::ConfigFile::HostPath(settings().rclone_path);
    assert!(repositories_overlap(&plan, &other));
    let source = Resolved {
        uid: "website-uid".into(),
        workload: None,
    };
    let (_, job) = cronjob(
        &settings(),
        &plan,
        &source,
        Operation::Backup,
        &plan.spec.schedule,
    )
    .unwrap();
    let pod = &job["spec"]["jobTemplate"]["spec"]["template"]["spec"];
    for container in [&pod["initContainers"][0], &pod["containers"][0]] {
        assert!(container["env"].as_array().unwrap().contains(&json!({
            "name": "RESTIC_REPOSITORY",
            "value": "rclone:offsite:backups/nginx/website"
        })));
    }
}
