use anyhow::{Context, Result, ensure};
use jiff::{SpanRelativeTo, fmt::friendly::SpanParser};
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(CustomResource, Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[kube(
    group = "kuberestic.io",
    version = "v1alpha1",
    kind = "BackupPlan",
    namespaced,
    status = "PlanStatus",
    shortname = "bplan",
    printcolumn(name = "Phase", type_ = "string", json_path = ".status.phase"),
    printcolumn(
        name = "LastBackup",
        type_ = "date",
        json_path = ".status.lastBackupTime"
    ),
    printcolumn(name = "Suspended", type_ = "boolean", json_path = ".spec.suspend")
)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupPlanSpec {
    #[serde(default)]
    pub suspend: bool,
    pub schedule: String,
    pub time_zone: String,
    #[schemars(with = "Option<i64>", range(min = 1, max = u32::MAX))]
    pub job_timeout_seconds: Option<std::num::NonZeroU32>,
    pub source: Source,
    #[serde(default)]
    pub strategy: Strategy,
    pub repository: Repository,
    #[serde(default)]
    pub hooks: Hooks,
    pub retention: Option<Retention>,
    pub prune: Option<Prune>,
    pub check: Option<Check>,
}

impl BackupPlanSpec {
    pub fn worker_node(&self) -> Option<&str> {
        match (&self.repository.backend, &self.source) {
            (RepositoryBackend::HostPath { node_name, .. }, _)
            | (_, Source::HostPath { node_name, .. }) => Some(node_name),
            _ => None,
        }
    }

    pub(crate) fn schedules(&self) -> Vec<(Operation, &str)> {
        let mut result = vec![(Operation::Backup, self.schedule.as_str())];
        if let Some(p) = &self.prune {
            result.push((Operation::Prune, p.schedule.as_str()));
        }
        if let Some(c) = &self.check {
            result.push((Operation::Check, c.schedule.as_str()));
        }
        result
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    HostPath {
        path: String,
        #[serde(rename = "nodeName")]
        node_name: String,
    },
    PersistentVolumeClaim {
        #[serde(rename = "claimName")]
        claim_name: String,
    },
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, JsonSchema, PartialEq, Eq)]
pub enum Kind {
    Deployment,
    StatefulSet,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScaleDown {
    pub kind: Kind,
    pub name: String,
    pub max_downtime: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Quiesce {
    pub scale_down: ScaleDown,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum StageVolume {
    EmptyDir(k8s_openapi::api::core::v1::EmptyDirVolumeSource),
    HostPath(k8s_openapi::api::core::v1::HostPathVolumeSource),
    PersistentVolumeClaim(k8s_openapi::api::core::v1::PersistentVolumeClaimVolumeSource),
    Ephemeral(Box<k8s_openapi::api::core::v1::EphemeralVolumeSource>),
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
pub enum StageMethod {
    Copy,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Staging {
    pub method: StageMethod,
    pub volume: Option<StageVolume>,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct Strategy {
    pub quiesce: Option<Quiesce>,
    pub staging: Option<Staging>,
}

impl Strategy {
    pub fn check_staging_limit(&self, bytes: u64) -> Result<()> {
        if let Some(StageVolume::EmptyDir(volume)) =
            self.staging.as_ref().and_then(|s| s.volume.as_ref())
            && let Some(limit) = &volume.size_limit
        {
            let quantity = limit
                .0
                .parse::<k8s_quantity::Quantity>()
                .context("invalid staging emptyDir.sizeLimit")?;
            ensure!(
                quantity > k8s_quantity::Quantity::from(0),
                "staging emptyDir.sizeLimit must be positive"
            );
            ensure!(
                quantity >= k8s_quantity::Quantity::from(bytes),
                "source size ({bytes} bytes) exceeds staging emptyDir.sizeLimit ({})",
                limit.0
            );
        }
        Ok(())
    }

    pub fn downtime(&self) -> Result<Option<Duration>> {
        let Some(q) = &self.quiesce else {
            return Ok(None);
        };
        let limit = SpanParser::new()
            .parse_span(&q.scale_down.max_downtime)
            .and_then(|span| span.to_duration(SpanRelativeTo::days_are_24_hours()))
            .context("invalid maxDowntime")?;
        let limit = Duration::try_from(limit).context("negative maxDowntime")?;
        ensure!(
            (Duration::from_secs(1)..=Duration::from_hours(24)).contains(&limit),
            "maxDowntime must be between 1s and 24h"
        );
        Ok(Some(limit))
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
// kube expands oneOf into structural properties before the API server prunes unknown fields.
#[schemars(!deny_unknown_fields)]
pub struct Repository {
    #[serde(flatten)]
    pub backend: RepositoryBackend,
    pub password: Password,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Password {
    Shared(#[schemars(with = "bool", extend("enum" = [true]))] SharedPassword),
    SecretRef(SecretKey),
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug)]
#[serde(try_from = "bool", into = "bool")]
pub struct SharedPassword;

impl TryFrom<bool> for SharedPassword {
    type Error = &'static str;

    fn try_from(value: bool) -> Result<Self, Self::Error> {
        value.then_some(Self).ok_or("password.shared must be true")
    }
}

impl From<SharedPassword> for bool {
    fn from(_: SharedPassword) -> Self {
        true
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RepositoryBackend {
    HostPath {
        path: String,
        node_name: String,
    },
    PersistentVolumeClaim {
        claim_name: String,
        sub_path: Option<String>,
    },
    Rclone {
        remote: String,
        path: String,
        config: ConfigFile,
    },
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum ConfigFile {
    HostPath(String),
    SecretRef(SecretKey),
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretKey {
    pub name: String,
    pub key: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Hooks {
    pub pre_backup: Option<PreBackupHook>,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreBackupHook {
    pub image: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub timeout: Option<String>,
}

impl PreBackupHook {
    pub fn timeout(&self) -> Result<Duration> {
        let span = SpanParser::new()
            .parse_span(self.timeout.as_deref().unwrap_or("1m"))
            .and_then(|span| span.to_duration(SpanRelativeTo::days_are_24_hours()))
            .context("invalid preBackup timeout")?;
        let duration = Duration::try_from(span).context("negative preBackup timeout")?;
        ensure!(
            (Duration::from_secs(1)..=Duration::from_hours(24)).contains(&duration),
            "preBackup timeout must be between 1s and 24h"
        );
        Ok(duration)
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[derive(Default)]
pub struct Retention {
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Prune {
    pub schedule: String,
    #[schemars(range(max = 100))]
    pub max_unused_percent: Option<u8>,
}
#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Check {
    pub schedule: String,
    #[schemars(range(max = 100))]
    pub read_data_subset_percent: Option<u8>,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Backup,
    Prune,
    Check,
}

impl Operation {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::Prune => "prune",
            Self::Check => "check",
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanStatus {
    pub managed_worker: bool,
    pub observed_generation: i64,
    pub phase: Phase,
    pub message: String,
    pub last_backup_time: Option<String>,
    pub last_pod_uid: Option<String>,
    pub completed_pod_uids: Vec<String>,
    pub active: Option<Run>,
}
#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema, PartialEq, Eq, Default, Copy)]
pub enum Phase {
    #[default]
    Pending,
    Ready,
    Suspended,
    Invalid,
    Stopping,
    Copying,
    Restoring,
    Running,
    Failed,
    Succeeded,
    Warning,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub operation: Operation,
    pub pod: String,
    pub pod_uid: String,
    pub workload: Option<WorkloadRef>,
    pub staged: bool,
    pub result: Option<Phase>,
    pub deadline: Option<i64>,
    pub aborted: bool,
    pub next_restore_alert: Option<i64>,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema, PartialEq, Eq)]
pub struct WorkloadRef {
    pub kind: Kind,
    pub name: String,
    pub uid: String,
}
