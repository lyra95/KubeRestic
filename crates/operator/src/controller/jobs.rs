use crate::api::{
    BackupPlan, BackupPlanSpec, ConfigFile, Operation, Password, Repository, RepositoryBackend,
    SecretKey,
};
use crate::{Settings, source::Resolved};
use anyhow::{Context, Result};
use k8s_openapi::api::batch::v1::CronJob;
use kube::{
    Api, ResourceExt,
    api::{Patch, PatchParams},
};
use serde_json::{Value, json};

pub const OWNER: &str = "kuberestic.io/plan-uid";
pub const ACTION: &str = "kuberestic.io/operation";
pub const GENERATION: &str = "kuberestic.io/generation";
pub const SOURCE_UID: &str = "kuberestic.io/source-uid";

fn secret_volume(name: &str, s: &SecretKey, file: &str) -> Value {
    // A missing projection must fail the worker instead of leaving a Pod waiting for a Secret.
    json!({
        "name": name,
        "secret": {
            "secretName": s.name,
            "optional": true,
            "defaultMode": 256,
            "items": [{ "key": s.key, "path": file }]
        }
    })
}

pub fn schedules(
    settings: &Settings,
    plan: &BackupPlan,
    source: &Resolved,
) -> Result<Vec<(String, Value)>> {
    plan.spec
        .schedules()
        .into_iter()
        .map(|(op, schedule)| cronjob(settings, plan, source, op, schedule))
        .collect()
}

// Keep the typed API error for retry decisions, but omit its debug representation from status.
pub fn validation_message(error: &anyhow::Error) -> String {
    if let Some(kube::Error::Api(status)) = error.downcast_ref::<kube::Error>() {
        let mut message = String::new();
        for cause in error.chain().take_while(|cause| !cause.is::<kube::Error>()) {
            message.push_str(&cause.to_string());
            message.push_str(": ");
        }
        message.push_str(&status.message);
        return message;
    }
    format!("{error:#}")
}

// Ask the same API server that will receive the actual apply, including its admission policies.
pub async fn preflight(api: &Api<CronJob>, jobs: &[(String, Value)]) -> Result<()> {
    futures::future::try_join_all(jobs.iter().map(|(name, job)| async move {
        api.patch(
            name,
            &PatchParams::apply("kuberestic").dry_run(),
            &Patch::Apply(job),
        )
        .await
        .map(|_| ())
        .with_context(|| format!("CronJob {name} dry run failed"))
    }))
    .await?;
    Ok(())
}

pub fn cronjob(
    settings: &Settings,
    plan: &BackupPlan,
    source: &Resolved,
    op: Operation,
    schedule: &str,
) -> Result<(String, Value)> {
    let uid = plan.uid().context("missing plan UID")?;
    let namespace = plan.namespace().context("missing plan namespace")?;
    // Keep the full UUID within the 52-character CronJob name limit.
    let name = format!("kuberestic-{}-{}", uid.replace('-', ""), op.name());
    let spec = &plan.spec;
    let generation = plan.metadata.generation.unwrap_or_default().to_string();
    let labels = json!({
        (OWNER): uid,
        (ACTION): op.name(),
        (GENERATION): generation,
        (SOURCE_UID): source.uid
    });
    let base_env = vec![
        json!({"name":"PLAN_NAMESPACE","value":namespace}),
        json!({"name":"PLAN_NAME","value":plan.name_any()}),
        json!({"name":"PLAN_UID","value":uid}),
        json!({"name":"PLAN_GENERATION","value":generation}),
        json!({"name":"POD_UID","valueFrom":{"fieldRef":{"fieldPath":"metadata.uid"}}}),
        json!({"name":"TZ","value":spec.time_zone}),
    ];
    let template = worker_template(
        settings,
        spec,
        op,
        &labels,
        &base_env,
        &crate::access::identity(settings, plan)?,
    );
    let job = json!({
        "apiVersion": "batch/v1",
        "kind": "CronJob",
        "metadata": {
            "name": name,
            "namespace": namespace,
            "labels": labels,
            "annotations": {"kuberestic.io/plan": format!("{}/{}",namespace,plan.name_any())}
        },
        "spec": {
            "schedule": schedule,
            "timeZone": spec.time_zone,
            "suspend": spec.suspend,
            "concurrencyPolicy": "Forbid",
            "startingDeadlineSeconds": 300,
            "jobTemplate": {
                "metadata": {"labels": labels},
                "spec": {
                    "backoffLimit": 0,
                    "activeDeadlineSeconds": spec.job_timeout_seconds.map_or(86_400, std::num::NonZeroU32::get),
                    "template": template
                }
            }
        }
    });
    Ok((name, job))
}

fn credential_inputs(repo: &Repository, volumes: &mut Vec<Value>) -> Vec<Value> {
    let mut inputs = Vec::new();
    if let Password::SecretRef(password) = &repo.password {
        volumes.push(secret_volume("password", password, "password"));
        inputs.push(json!({ "name": "password", "mountPath": "/keys", "readOnly": true }));
    }
    if let RepositoryBackend::Rclone { config, .. } = &repo.backend {
        let (volume, path) = match config {
            ConfigFile::HostPath(path) => (
                json!({
                    "name": "rclone",
                    "hostPath": { "path": path, "type": "File" }
                }),
                "/config/rclone.conf",
            ),
            ConfigFile::SecretRef(secret) => {
                (secret_volume("rclone", secret, "rclone.conf"), "/config")
            }
        };
        volumes.push(volume);
        inputs.push(json!({ "name": "rclone", "mountPath": path, "readOnly": true }));
    }
    inputs
}

fn configure_repository(
    backend: &RepositoryBackend,
    env: &mut Vec<Value>,
    volumes: &mut Vec<Value>,
    mounts: &mut Vec<Value>,
) {
    let location = match backend {
        RepositoryBackend::Rclone { remote, path, .. } => {
            env.push(json!({ "name": "RCLONE_CONFIG", "value": "/credentials/rclone.conf" }));
            format!("rclone:{remote}:{path}")
        }
        RepositoryBackend::HostPath { path, .. } => {
            volumes.push(json!({
                "name": "repository",
                "hostPath": { "path": path, "type": "Directory" }
            }));
            mounts.push(json!({ "name": "repository", "mountPath": "/repository" }));
            "/repository".into()
        }
        RepositoryBackend::PersistentVolumeClaim {
            claim_name,
            sub_path,
        } => {
            volumes.push(json!({
                "name": "repository",
                "persistentVolumeClaim": {"claimName": claim_name}
            }));
            let mut mount = json!({ "name": "repository", "mountPath": "/repository" });
            if let Some(path) = sub_path {
                mount["subPath"] = json!(path);
            }
            mounts.push(mount);
            "/repository".into()
        }
    };
    env.extend([
        json!({ "name": "RESTIC_REPOSITORY", "value": location }),
        json!({ "name": "RESTIC_PASSWORD_FILE", "value": "/credentials/password" }),
    ]);
}

fn pre_backup_container(hook: &crate::api::PreBackupHook, origin: &Value) -> Value {
    json!({
        "name":"pre-backup",
        "image":hook.image,
        "command":hook.command,
        "args":hook.args,
        "volumeMounts":[origin],
        "securityContext":{
            "allowPrivilegeEscalation":false,
            "capabilities":{"drop":["ALL"],"add":["DAC_READ_SEARCH"]}
        }
    })
}

fn worker_api_volume() -> Value {
    // Replace automatic token injection with an explicit projection for worker steps only.
    json!({
        "name": "worker-api",
        "projected": {
            "sources": [
                {"serviceAccountToken": {"path": "token", "expirationSeconds": 3600}},
                {"configMap": {"name": "kube-root-ca.crt", "items": [{"key": "ca.crt", "path": "ca.crt"}]}},
                {"downwardAPI": {"items": [{"path": "namespace", "fieldRef": {"fieldPath": "metadata.namespace"}}]}}
            ]
        }
    })
}

fn worker_template(
    settings: &Settings,
    spec: &BackupPlanSpec,
    op: Operation,
    labels: &Value,
    base_env: &[Value],
    account: &str,
) -> Value {
    let repo = &spec.repository;
    let affinity = spec.worker_node().map(|node_name| json!({
        "nodeAffinity": {
            "requiredDuringSchedulingIgnoredDuringExecution": {
                "nodeSelectorTerms": [{
                    "matchFields": [{"key":"metadata.name","operator":"In","values":[node_name]}]
                }]
            }
        }
    }));
    let hook = spec
        .hooks
        .pre_backup
        .as_ref()
        .filter(|_| op == Operation::Backup);
    let container = |step: &str, mut mounts: Vec<Value>, env: &[Value]| {
        mounts.push(json!({"name":"worker-api","mountPath":"/var/run/secrets/kubernetes.io/serviceaccount","readOnly":true}));
        let mut capabilities = vec!["DAC_READ_SEARCH"];
        // Staged data keeps source ownership and may contain read-only directories.
        if spec.strategy.staging.is_some() && matches!(step, "backup" | "copy") {
            capabilities.extend(["DAC_OVERRIDE", "FOWNER"]);
        }
        if step == "copy" {
            capabilities.extend(["CHOWN", "FSETID"]);
        }
        json!({
            "name": step,
            "image": settings.image,
            "args": ["worker", step],
            "env": env,
            "volumeMounts": mounts,
            "securityContext": {
                "allowPrivilegeEscalation": false,
                "capabilities": {"drop": ["ALL"], "add": capabilities}
            }
        })
    };
    let mut env = base_env.to_vec();
    let mut volumes = vec![json!({
        "name": "credentials",
        "emptyDir": { "medium": "Memory" }
    })];
    let mut inputs = credential_inputs(repo, &mut volumes);
    let mut mounts = Vec::new();
    configure_repository(&repo.backend, &mut env, &mut volumes, &mut mounts);
    if matches!(repo.password, Password::Shared(_)) {
        env.push(json!({ "name": "OPERATOR_NAMESPACE", "value": settings.namespace }));
    }
    let credentials = json!({ "name": "credentials", "mountPath": "/credentials" });
    inputs.push(credentials);
    let mut init = vec![];
    if op == Operation::Backup {
        inputs.extend(mounts.clone());
        mounts
            .push(json!({ "readOnly": true, "name": "credentials", "mountPath": "/credentials" }));
        volumes.push(spec.source.volume());
        let origin = json!({"name":"source","mountPath":"/source","readOnly":true});
        let mut stage_mounts = vec![origin.clone()];
        if let Some(staging) = &spec.strategy.staging {
            let mut volume = staging
                .volume
                .as_ref()
                .map_or_else(|| json!({"emptyDir":{}}), |v| json!(v));
            volume["name"] = json!("snapshots");
            if volume.get("hostPath").is_some() && volume["hostPath"]["type"].is_null() {
                volume["hostPath"]["type"] = json!("Directory");
            }
            volumes.push(volume);
            let stage = json!({"name":"snapshots","mountPath":"/snapshots","subPathExpr":"$(PLAN_UID)/$(POD_UID)"});
            stage_mounts.push(stage.clone());
            mounts.push(stage);
        } else {
            mounts.push(origin.clone());
        }
        inputs.extend(stage_mounts.clone());
        init.push(container("validate", inputs, &env));
        if let Some(hook) = hook {
            init.push(pre_backup_container(hook, &origin));
        }
        if spec.strategy.staging.is_some() {
            init.push(container("copy", stage_mounts, base_env));
        }
    } else {
        mounts.extend(inputs);
    }
    volumes.push(worker_api_volume());
    let worker = container(op.name(), mounts, &env);
    json!({
        "metadata": {"labels": labels},
        "spec": {
            "affinity":affinity,
            "serviceAccountName": account,
            "automountServiceAccountToken":false,
            "restartPolicy": "Never",
            "securityContext": {"seccompProfile": {"type": "RuntimeDefault"}},
            "initContainers": init,
            "containers": [worker],
            "volumes": volumes
        }
    })
}
