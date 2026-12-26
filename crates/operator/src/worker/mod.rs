mod credentials;
pub mod restic;
mod storage;

use crate::api::{BackupPlan, Operation, Phase};
use crate::source::validation::source_size;
use anyhow::{Context, Result, bail, ensure};
use kube::{Api, Client, ResourceExt};
use restic::{forget_args, restic_args};
use std::{env, path::Path, time::Duration};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

pub const RETENTION_FAILED: i32 = 90;

fn check_retention(result: Result<i32>) -> Result<()> {
    let code = result.context("could not execute restic forget")?;
    ensure!(code == 0, "restic forget exited with code {code}");
    Ok(())
}

struct Gate {
    api: Api<BackupPlan>,
    name: String,
    uid: String,
    pod: String,
    generation: i64,
}

impl Gate {
    async fn load(&self) -> Result<BackupPlan> {
        let plan = self.api.get(&self.name).await?;
        ensure!(
            plan.uid().as_deref() == Some(&self.uid)
                && plan.metadata.generation == Some(self.generation)
                && plan.metadata.deletion_timestamp.is_none()
                && !plan.spec.suspend,
            "stale or suspended plan"
        );
        Ok(plan)
    }

    async fn wait(&self, phase: Phase) -> Result<BackupPlan> {
        timeout(Duration::from_secs(3600), async {
            loop {
                let plan = self.load().await?;
                ensure!(
                    plan.status
                        .as_ref()
                        .is_none_or(|s| s.phase != Phase::Invalid),
                    "invalid plan"
                );
                ensure!(
                    plan.status.as_ref().and_then(|s| s.last_pod_uid.as_ref()) != Some(&self.pod),
                    "run already ended"
                );
                if let Some(status) = &plan.status
                    && let Some(run) = &status.active
                    && run.pod_uid == self.pod
                {
                    ensure!(!run.aborted, "run cancelled");
                    if status.phase == phase {
                        return Ok(plan);
                    }
                }
                sleep(Duration::from_secs(1)).await;
            }
        })
        .await
        .context("controller grant expired")?
    }
}

async fn check_space(size: u64) -> Result<()> {
    let out = Command::new("df")
        .args(["-B1", "--output=avail", "/snapshots"])
        .output()
        .await?;
    ensure!(out.status.success(), "df failed");
    let available = std::str::from_utf8(&out.stdout)?
        .split_whitespace()
        .last()
        .context("df output missing")?
        .parse::<u64>()?;
    ensure!(available > size, "insufficient staging space");
    Ok(())
}

async fn within_deadline<T>(
    plan: &BackupPlan,
    future: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    if plan.spec.strategy.quiesce.is_none() {
        return future.await;
    }
    let deadline = plan
        .status
        .as_ref()
        .and_then(|s| s.active.as_ref())
        .and_then(|r| r.deadline)
        .context("no downtime deadline")?;
    let remaining = deadline
        .checked_sub(jiff::Timestamp::now().as_second())
        .context("invalid deadline")?;
    ensure!(remaining > 0, "deadline passed");
    timeout(Duration::from_secs(u64::try_from(remaining)?), future)
        .await
        .context("downtime exceeded")?
}

// The snapshot mount is scoped to one plan UID and worker Pod UID.
struct Snapshot<'a>(Option<&'a str>);
impl Drop for Snapshot<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.0
            && let Err(e) = std::fs::remove_dir_all(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("staging cleanup failed: {e}");
        }
    }
}

/// Execute one worker step and return its exit code.
///
/// # Errors
/// Returns an error if configuration, authorization, or step execution fails.
pub async fn run(step: &str) -> Result<i32> {
    let namespace = env::var("PLAN_NAMESPACE")?;
    let client = Client::try_default().await?;
    let gate = Gate {
        api: Api::namespaced(client.clone(), &namespace),
        name: env::var("PLAN_NAME")?,
        uid: env::var("PLAN_UID")?,
        pod: env::var("POD_UID")?,
        generation: env::var("PLAN_GENERATION")?.parse()?,
    };
    let source = Path::new("/source");
    let snapshot = format!("/snapshots/{}", gate.name);
    match step {
        "validate" => {
            let plan = gate.wait(Phase::Pending).await?;
            timeout(Duration::from_mins(2), async {
                credentials::prepare(client, &plan.spec.repository).await?;
                restic::preflight().await
            })
            .await
            .context("repository preflight exceeded two minutes")??;
            storage::check_mounts(&plan.spec)?;
            let size = source_size(source)?;
            if plan.spec.strategy.staging.is_some() {
                plan.spec.strategy.check_staging_limit(size)?;
                check_space(size).await?;
            }
            Ok(0)
        }
        "copy" => {
            let plan = gate.wait(Phase::Copying).await?;
            std::fs::create_dir(&snapshot)?;
            let mut cleanup = Snapshot(Some(&snapshot));
            within_deadline(&plan, async {
                let copied = Command::new("cp")
                    .args(["-a", "--", "/source/.", &snapshot])
                    .kill_on_drop(true)
                    .status()
                    .await?;
                ensure!(copied.success(), "copy failed");
                Ok::<(), anyhow::Error>(())
            })
            .await?;
            cleanup.0 = None;
            Ok(0)
        }
        "backup" | "prune" | "check" => {
            let _cleanup = (step == "backup" && Path::new("/snapshots").is_dir())
                .then(|| Snapshot(Some(&snapshot)));
            let plan = gate.wait(Phase::Running).await?;
            let op = plan
                .status
                .as_ref()
                .and_then(|s| s.active.as_ref())
                .context("missing active run")?
                .operation;
            ensure!(op.name() == step, "operation mismatch");
            if op != Operation::Backup {
                credentials::prepare(client, &plan.spec.repository).await?;
            }
            let tag = format!("backup-plan={namespace}/{}", gate.name);
            let path = if plan.spec.strategy.staging.is_none() {
                "/source"
            } else {
                &snapshot
            };
            let task = async {
                let result = restic::run(restic_args(&plan.spec, op, &tag, path)?).await?;
                if op == Operation::Backup
                    && result == 0
                    && let Some(retention) = &plan.spec.retention
                    && let Err(error) =
                        check_retention(restic::run(forget_args(retention, &tag)?).await)
                {
                    eprintln!("snapshot created but retention failed: {error:#}");
                    return Ok(RETENTION_FAILED);
                }
                Ok(result)
            };
            if op == Operation::Backup && plan.spec.strategy.staging.is_none() {
                within_deadline(&plan, task).await
            } else {
                task.await
            }
        }
        _ => bail!("unknown worker step"),
    }
}

#[cfg(test)]
mod tests {
    use super::check_retention;

    #[test]
    fn retention_distinguishes_execution_errors_from_exit_codes() {
        check_retention(Ok(0)).unwrap();
        let exit = check_retention(Ok(11)).unwrap_err();
        assert_eq!(exit.to_string(), "restic forget exited with code 11");
        let cause = std::io::Error::from(std::io::ErrorKind::NotFound);
        let error = check_retention(Err(cause.into())).unwrap_err();
        assert_eq!(error.to_string(), "could not execute restic forget");
        assert!(error.is::<std::io::Error>());
    }
}
