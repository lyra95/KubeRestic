use anyhow::{Context, Result, bail};
use kuberestic_operator::{Settings, run_worker, start};
use std::{env, process::ExitCode};

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("controller") => {
            let self_signed = match &args[1..] {
                [] => false,
                [flag] if flag == "--self-signed" => true,
                _ => bail!("usage: kuberestic-operator controller [--self-signed]"),
            };
            start(
                Settings {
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
            "usage: kuberestic-operator controller [--self-signed] | worker validate|copy|backup|prune|check"
        ),
    }
    Ok(ExitCode::SUCCESS)
}
