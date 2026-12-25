use crate::api::{BackupPlanSpec, Operation, Retention};
use anyhow::{Context, Result, ensure};
use tokio::process::Command;

pub fn restic_args(
    spec: &BackupPlanSpec,
    operation: Operation,
    tag: &str,
    source: &str,
) -> Result<Vec<String>> {
    Ok(match operation {
        Operation::Backup => vec![
            "backup".into(),
            "--host".into(),
            "kuberestic".into(),
            "--tag".into(),
            tag.into(),
            source.into(),
        ],
        Operation::Check => {
            let mut args = vec!["check".into()];
            match spec
                .check
                .as_ref()
                .context("check disabled")?
                .read_data_subset_percent
                .unwrap_or(0)
            {
                0 => (),
                100 => args.push("--read-data".into()),
                n => args.push(format!("--read-data-subset={n}%")),
            }
            args
        }
        Operation::Prune => {
            let mut args = vec!["prune".into()];
            if let Some(n) = spec
                .prune
                .as_ref()
                .context("prune disabled")?
                .max_unused_percent
            {
                args.push(format!("--max-unused={n}%"));
            }
            args
        }
    })
}

pub fn forget_args(r: &Retention, tag: &str) -> Result<Vec<String>> {
    let mut args = vec![
        "forget".into(),
        "--tag".into(),
        tag.into(),
        "--host".into(),
        "kuberestic".into(),
    ];
    for (flag, n) in [
        ("--keep-daily", r.daily),
        ("--keep-weekly", r.weekly),
        ("--keep-monthly", r.monthly),
    ] {
        if n > 0 {
            args.extend([flag.into(), n.to_string()]);
        }
    }
    ensure!(args.len() > 5, "empty retention policy");
    Ok(args)
}

pub(super) async fn run(args: Vec<String>) -> Result<i32> {
    let result = Command::new("restic")
        .args(args)
        .kill_on_drop(true)
        .status()
        .await?;
    Ok(result.code().unwrap_or(1))
}

pub(super) async fn preflight() -> Result<()> {
    let status = Command::new("restic")
        .args(["--no-lock", "cat", "config"])
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .status()
        .await?;
    ensure!(status.success(), "cannot open Restic repository ({status})");
    Ok(())
}
