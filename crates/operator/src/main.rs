use anyhow::{Context, Result, bail};
use kube::CustomResourceExt;
use kuberestic::{BackupPlan, Settings, run_worker, start};
use std::{env, process::ExitCode};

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
                    namespace: env::var("POD_NAMESPACE")
                        .context("missing or invalid POD_NAMESPACE")?,
                    image: env::var("WORKER_IMAGE").context("missing or invalid WORKER_IMAGE")?,
                    local_root: env::var("LOCAL_REPOSITORY_ROOT")
                        .context("missing or invalid LOCAL_REPOSITORY_ROOT")?,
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
