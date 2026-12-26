use anyhow::{Context, Result, bail};
use kube::CustomResourceExt;
use kuberestic::{BackupPlan, Settings, run_worker, start};
use std::{env, process::ExitCode};

fn namespaces(key: &str) -> std::collections::BTreeSet<String> {
    match env::var_os(key) {
        Some(value) if !value.is_empty() => value
            .to_string_lossy()
            .split(',')
            .map(String::from)
            .collect(),
        _ => std::collections::BTreeSet::new(),
    }
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("crd") => {
            let text = serde_yaml_ng::to_string(&BackupPlan::crd())?;
            if let Some(path) = args.get(1) {
                std::fs::write(path, text)?;
            } else {
                print!("{text}");
            }
        }
        Some("controller") => {
            let self_signed = match &args[1..] {
                [] => false,
                [flag] if flag == "--self-signed" => true,
                _ => bail!("usage: kuberestic controller [--self-signed]"),
            };
            start(
                Settings {
                    managed_namespaces: namespaces("MANAGED_WORKER_NAMESPACES"),
                    rollback_namespaces: namespaces("ROLLBACK_WORKER_NAMESPACES"),
                    namespace: env::var("POD_NAMESPACE").unwrap_or_default(),
                    image: env::var("WORKER_IMAGE").unwrap_or_default(),
                    local_root: env::var("LOCAL_REPOSITORY_ROOT").unwrap_or_default(),
                    rclone_path: match env::var("RCLONE_CONFIG_PATH") {
                        Ok(path) => path,
                        Err(env::VarError::NotPresent) => String::new(),
                        Err(e) => return Err(e).context("invalid RCLONE_CONFIG_PATH"),
                    },
                },
                self_signed,
            )
            .await?;
        }
        Some("worker") if args.len() == 2 => {
            return Ok(ExitCode::from(u8::try_from(run_worker(&args[1]).await?)?));
        }
        _ => bail!(
            "usage: kuberestic crd [path] | controller [--self-signed] | worker validate|copy|backup|prune|check"
        ),
    }
    Ok(ExitCode::SUCCESS)
}
