use crate::{
    api::{BackupPlan, Operation},
    controller::jobs::{OWNER, cronjob},
    fixtures::{example, settings},
};
use k8s_openapi::api::batch::v1::CronJob;
use kube::ResourceExt;
use serde_json::{Value, json};
use std::{fs, process::Command};
use tempfile::tempdir;

const EXAMPLES: [&str; 7] = [
    "basic",
    "advanced/pvc-repository",
    "advanced/remote-storage",
    "advanced/validation",
    "advanced/maintenance",
    "advanced/deployment",
    "advanced/statefulset",
];

fn example_cronjobs() -> Vec<(Operation, Value)> {
    let mut manifests = Vec::new();
    for name in EXAMPLES {
        let p = example(name);
        let settings = settings();
        settings.check(&p).unwrap();
        assert!(!p.spec.suspend);
        let source = crate::source::Resolved {
            uid: "hostpath".into(),
            workload: None,
        };
        let jobs = p.spec.schedules();
        assert_eq!(
            jobs.len(),
            if name == "advanced/maintenance" { 3 } else { 1 }
        );
        for (op, schedule) in jobs {
            let (_, job) = cronjob(&settings, &p, &source, op, schedule).unwrap();
            if op == Operation::Backup {
                let init =
                    &job["spec"]["jobTemplate"]["spec"]["template"]["spec"]["initContainers"];
                assert_eq!(
                    init.as_array().unwrap().last().unwrap()["name"] == "copy",
                    p.spec.strategy.staging.is_some(),
                    "{name}"
                );
            }
            manifests.push((op, job));
        }
    }
    manifests
}

#[test]
fn job_timeout_applies_to_backup_and_maintenance() {
    let mut plan = example("advanced/maintenance");
    plan.spec.job_timeout_seconds = std::num::NonZeroU32::new(7200);
    let source = crate::source::Resolved {
        uid: "hostpath".into(),
        workload: None,
    };
    for (_, job) in crate::controller::jobs::schedules(&settings(), &plan, &source).unwrap() {
        assert_eq!(
            job["spec"]["jobTemplate"]["spec"]["activeDeadlineSeconds"],
            7200
        );
    }
    let mut invalid = json!(plan);
    invalid["spec"]["jobTimeoutSeconds"] = json!(0);
    assert!(serde_json::from_value::<BackupPlan>(invalid).is_err());
}

#[test]
#[ignore = "requires kubeconform on PATH"]
fn cronjob_schemas() {
    let dir = tempdir().unwrap();
    let mut command = Command::new("kubeconform");
    command.args(["-strict", "-kubernetes-version", "1.37.0"]);
    for (index, (_, job)) in example_cronjobs().into_iter().enumerate() {
        let path = dir.path().join(format!("cronjob-{index}.json"));
        fs::write(&path, serde_json::to_vec(&job).unwrap()).unwrap();
        command.arg(path);
    }
    let status = command.status().expect("kubeconform must be on PATH");
    assert!(status.success());
}

#[test]
fn examples_generate_valid_active_cronjobs() {
    for (op, job) in example_cronjobs() {
        let typed: CronJob = serde_json::from_value(job.clone()).unwrap();
        assert!(typed.name_any().len() <= 52);
        assert_eq!(job["spec"]["timeZone"], "Etc/UTC");
        assert_eq!(job["spec"]["suspend"], false);
        assert_eq!(
            job["spec"]["jobTemplate"]["spec"]["activeDeadlineSeconds"],
            86_400
        );
        let pod = &job["spec"]["jobTemplate"]["spec"]["template"]["spec"];
        assert_eq!(pod["restartPolicy"], "Never");
        assert!(!pod.to_string().contains("telegram"));
        let init = pod["initContainers"].as_array().unwrap();
        let hook = init.iter().find(|c| c["name"] == "pre-backup");
        if let Some(hook) = hook {
            assert_eq!(op, Operation::Backup);
            assert_eq!(init[0]["name"], "validate");
            assert_eq!(init[1], *hook);
            assert_eq!(
                hook["volumeMounts"],
                json!([{"name":"source","mountPath":"/source","readOnly":true}])
            );
            assert_eq!(pod["automountServiceAccountToken"], false);
            assert!(hook.get("env").is_none());
            for worker in init
                .iter()
                .chain(pod["containers"].as_array().unwrap())
                .filter(|c| c["name"] != "pre-backup")
            {
                assert!(worker["volumeMounts"].to_string().contains("worker-api"));
            }
        }
        if op == Operation::Backup && init.last().unwrap()["name"] == "copy" {
            assert_eq!(init.last().unwrap()["volumeMounts"][0]["readOnly"], true);
            assert!(!pod["containers"][0].to_string().contains("/source"));
        } else if op == Operation::Backup {
            assert_eq!(init.len(), 1 + usize::from(hook.is_some()));
            assert!(pod["containers"][0].to_string().contains("/source"));
        } else {
            assert_eq!(pod["initContainers"], json!([]));
            assert!(!pod.to_string().contains("/srv/apps/"));
        }
    }
}

#[test]
fn cronjobs_require_plan_identity() {
    let cfg = settings();
    let mut plan = example("advanced/deployment");
    let mount = crate::source::Resolved {
        uid: "hostpath".into(),
        workload: None,
    };
    let build = |p: &BackupPlan| cronjob(&cfg, p, &mount, Operation::Backup, &p.spec.schedule);
    let uid = plan.metadata.uid.take();
    assert!(build(&plan).is_err());
    plan.metadata.uid = uid;
    let (name, job) = build(&plan).unwrap();
    assert_eq!(name, "kuberestic-bb4d95fae4a311ec8fea0242ac120002-backup");
    assert_eq!(job["metadata"]["labels"][OWNER], plan.uid().unwrap());
    plan.metadata.namespace = None;
    assert!(build(&plan).is_err());
}

#[test]
fn live_local_backup_omits_rclone_telegram_and_staging() {
    let p = example("basic");
    let cfg = settings();
    cfg.check(&p).unwrap();
    assert_eq!(p.spec.schedules().len(), 1);
    let mount = crate::source::Resolved {
        uid: "hostpath".into(),
        workload: None,
    };
    let (_, job) = cronjob(&cfg, &p, &mount, Operation::Backup, &p.spec.schedule).unwrap();
    let pod = &job["spec"]["jobTemplate"]["spec"]["template"]["spec"];
    assert_eq!(pod["initContainers"].as_array().unwrap().len(), 1);
    assert!(pod.to_string().contains("/repository"));
    for s in ["rclone", "telegram", "snapshots"] {
        assert!(!pod.to_string().contains(s));
    }
}

#[test]
fn staging_mounts_are_isolated_per_run() {
    for v in [
        json!({ "emptyDir": { "sizeLimit": "2Gi" } }),
        json!({ "hostPath": { "path": "/mnt/temp", "type": "DirectoryOrCreate" } }),
        json!({ "persistentVolumeClaim": { "claimName": "scratch" } }),
        json!({
            "ephemeral": {
                "volumeClaimTemplate": {
                    "spec": {
                        "accessModes": ["ReadWriteOnce"],
                        "resources": { "requests": { "storage": "10Gi" } }
                    }
                }
            }
        }),
    ] {
        let mut p = example("advanced/deployment");
        p.spec.strategy.staging.as_mut().unwrap().volume =
            Some(serde_json::from_value(v.clone()).unwrap());
        let cfg = settings();
        cfg.check(&p).unwrap();
        let resolved = crate::source::Resolved {
            uid: "hostpath".into(),
            workload: None,
        };
        let (_, job) = cronjob(&cfg, &p, &resolved, Operation::Backup, &p.spec.schedule).unwrap();
        let _: CronJob = serde_json::from_value(job.clone()).unwrap();
        let pod = &job["spec"]["jobTemplate"]["spec"]["template"]["spec"];
        let mut volume = pod["volumes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == "snapshots")
            .unwrap()
            .clone();
        volume.as_object_mut().unwrap().remove("name");
        assert_eq!(volume, v);
        for container in [
            &pod["initContainers"][0],
            &pod["initContainers"][1],
            &pod["containers"][0],
        ] {
            let mount = container["volumeMounts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["name"] == "snapshots")
                .unwrap();
            assert_eq!(mount["subPathExpr"], "$(PLAN_UID)/$(POD_UID)");
        }
    }
}

#[test]
fn remote_credentials_are_selected_independently() {
    let cfg = settings();
    let resolved = crate::source::Resolved {
        uid: "claim".into(),
        workload: None,
    };
    let overrides = example("advanced/remote-storage").spec.repository;
    for (password, config) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut plan = example("advanced/statefulset");
        if password {
            plan.spec
                .repository
                .password_secret_ref
                .clone_from(&overrides.password_secret_ref);
        }
        if config {
            plan.spec.repository.backend.clone_from(&overrides.backend);
        }
        cfg.check(&plan).unwrap();
        let (_, job) = cronjob(
            &cfg,
            &plan,
            &resolved,
            Operation::Backup,
            &plan.spec.schedule,
        )
        .unwrap();
        let pod = &job["spec"]["jobTemplate"]["spec"]["template"]["spec"];
        let volumes = pod["volumes"].as_array().unwrap();
        let volume = |name: &str| volumes.iter().find(|v| v["name"] == name);
        assert!(volume("repository").is_none());
        assert_eq!(
            volume("credentials").unwrap()["emptyDir"]["medium"],
            "Memory"
        );
        assert_eq!(volume("password").is_some(), password);
        assert_eq!(volume("rclone").is_some(), config);
        let validate = &pod["initContainers"][0];
        assert_eq!(
            validate["env"].to_string().contains("OPERATOR_NAMESPACE"),
            !password || !config
        );
        assert!(validate["env"].to_string().contains("rclone:offsite:"));
        assert!(!pod["initContainers"][1].to_string().contains("credentials"));
        assert_eq!(pod["containers"][0]["volumeMounts"][0]["readOnly"], true);
    }
}
