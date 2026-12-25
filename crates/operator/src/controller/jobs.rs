use crate::api::{BackupPlan, BackupPlanSpec, Operation, Repository, SecretKey, Source};
use crate::{Settings, source::Resolved};
use anyhow::{Context, Result};
use kube::ResourceExt;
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
    let template = worker_template(settings, spec, op, &labels, &base_env);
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
                "spec": {"backoffLimit": 0, "template": template}
            }
        }
    });
    Ok((name, job))
}

fn credential_inputs(repo: &Repository, volumes: &mut Vec<Value>) -> Vec<Value> {
    let mut inputs = Vec::new();
    if let Some(password) = &repo.password_secret_ref {
        volumes.push(secret_volume("password", password, "password"));
        inputs.push(json!({ "name": "password", "mountPath": "/keys", "readOnly": true }));
    }
    if let Some(remote) = &repo.rclone {
        let (volume, path) = remote.config.secret_ref.as_ref().map_or_else(
            || {
                (
                    json!({
                        "name": "rclone",
                        "hostPath": { "path": remote.config.host_path, "type": "File" }
                    }),
                    "/config/rclone.conf",
                )
            },
            |secret| (secret_volume("rclone", secret, "rclone.conf"), "/config"),
        );
        volumes.push(volume);
        inputs.push(json!({ "name": "rclone", "mountPath": path, "readOnly": true }));
    }
    inputs
}

fn worker_template(
    settings: &Settings,
    spec: &BackupPlanSpec,
    op: Operation,
    labels: &Value,
    base_env: &[Value],
) -> Value {
    let repo = &spec.repository;
    let affinity = match &spec.source {
        Source::HostPath { node_name, .. } => {
            json!({"nodeAffinity":{"requiredDuringSchedulingIgnoredDuringExecution":{"nodeSelectorTerms":[{"matchFields":[{"key":"metadata.name","operator":"In","values":[node_name]}]}]}}})
        }
        Source::PersistentVolumeClaim { .. } => Value::Null,
    };
    let container = |step: &str, mounts: Vec<Value>, env: &[Value]| {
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
    let uri = if repo.is_remote() {
        env.push(json!({ "name": "RCLONE_CONFIG", "value": "/credentials/rclone.conf" }));
        &repo.uri
    } else {
        volumes.push(json!({
            "name": "repository",
            "hostPath": { "path": repo.uri, "type": "Directory" }
        }));
        mounts.push(json!({ "name": "repository", "mountPath": "/repository" }));
        "/repository"
    };
    env.extend([
        json!({ "name": "RESTIC_REPOSITORY", "value": uri }),
        json!({ "name": "RESTIC_PASSWORD_FILE", "value": "/credentials/password" }),
    ]);
    if repo.needs_defaults() {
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
            mounts.push(origin);
        }
        inputs.extend(stage_mounts.clone());
        init.push(container("validate", inputs, &env));
        if spec.strategy.staging.is_some() {
            init.push(container("copy", stage_mounts, base_env));
        }
    } else {
        mounts.extend(inputs);
    }
    let worker = container(op.name(), mounts, &env);
    json!({
        "metadata": {"labels": labels},
        "spec": {
            "affinity":affinity,
            "serviceAccountName": "kuberestic-worker",
            "restartPolicy": "Never",
            "securityContext": {"seccompProfile": {"type": "RuntimeDefault"}},
            "initContainers": init,
            "containers": [worker],
            "volumes": volumes
        }
    })
}
