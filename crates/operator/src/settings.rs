use crate::api::BackupPlan;
use anyhow::{Context, Result, bail, ensure};
use kube::ResourceExt;

pub struct Settings {
    pub namespace: String,
    pub image: String,
    pub local_root: String,
    pub rclone_path: String,
    pub credential_secret: String,
    pub config_secret: String,
}

fn safe_path(s: &str) -> bool {
    s.split('/').all(|part| {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_ .".contains(&b))
    })
}

impl Settings {
    pub(crate) fn check(&self, p: &BackupPlan) -> Result<()> {
        let spec = &p.spec;
        let ns = p.namespace().context("namespace missing")?;
        ensure!(
            ns != self.namespace && !ns.starts_with("kube-"),
            "cannot back up system or operator namespace"
        );
        crate::source::check_spec(p)?;
        spec.strategy.downtime()?;
        let zone = jiff::tz::TimeZone::get(&spec.time_zone).context("invalid time zone")?;
        ensure!(
            zone.iana_name() == Some(spec.time_zone.as_str()),
            "invalid time zone"
        );
        for (_, schedule) in spec.schedules() {
            ensure!(
                schedule.split_whitespace().count() == 5 && !schedule.contains('='),
                "expected five cron fields"
            );
        }
        if let Some(r) = &spec.retention {
            ensure!(
                r.daily > 0 || r.monthly > 0 || r.weekly > 0,
                "retention cannot be empty"
            );
        }
        let repo = &spec.repository;
        let pw = &repo.password_secret_ref;
        ensure!(
            pw.name == self.credential_secret && pw.key == "restic-password",
            "unapproved password reference"
        );
        if let Some(remote) = repo.uri.strip_prefix("rclone:") {
            let (alias, path) = remote
                .split_once(':')
                .context("rclone URI requires remote:path")?;
            ensure!(
                !alias.is_empty()
                    && alias
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                    && safe_path(path),
                "unsafe remote name or path"
            );
            let cfg = &repo
                .rclone
                .as_ref()
                .context("missing rclone config")?
                .config;
            match (&cfg.host_path, &cfg.secret_ref) {
                (Some(h), None) if !h.is_empty() && *h == self.rclone_path => (),
                (None, Some(s)) if s.name == self.config_secret && s.key == "rclone.conf" => (),
                _ => bail!("specify exactly one approved rclone config"),
            }
        } else {
            ensure!(
                repo.rclone.is_none()
                    && repo.uri == format!("{}/{}/{}", self.local_root, ns, p.name_any()),
                "local repository must use the configured root/<namespace>/<plan>"
            );
        }
        Ok(())
    }
}
