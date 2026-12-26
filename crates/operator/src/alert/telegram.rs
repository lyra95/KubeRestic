use super::Event;
use anyhow::{Context, Result, ensure};
use std::{env, fs, io::ErrorKind, path::Path, time::Duration};

const ROOT: &str = "/etc/kuberestic/telegram";

pub(super) struct Telegram {
    pub(super) events: Vec<Event>,
    http: reqwest::Client,
}

impl Telegram {
    pub fn from_env() -> Result<Option<Self>> {
        let events = match env::var("TELEGRAM_EVENTS") {
            Ok(events) => events,
            Err(env::VarError::NotPresent) => return Ok(None),
            Err(error) => return Err(error).context("invalid TELEGRAM_EVENTS"),
        };
        Self::startup(&events, Path::new(ROOT))
    }

    fn startup(events: &str, root: &Path) -> Result<Option<Self>> {
        let config = Self::configure(events).context("invalid TELEGRAM_EVENTS")?;
        if config.is_some() {
            Self::credentials(root).context("invalid Telegram credentials")?;
        }
        Ok(config)
    }

    fn configure(events: &str) -> Result<Option<Self>> {
        if events.trim().is_empty() {
            return Ok(None);
        }
        let events = events
            .split(',')
            .map(|name| serde_json::from_value(serde_json::Value::String(name.trim().to_owned())))
            .collect::<Result<Vec<Event>, _>>()?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Some(Self { events, http }))
    }

    // Read projected keys on demand so kubelet can rotate them without a restart.
    fn credentials(root: &Path) -> Result<Option<(String, String)>> {
        let read = |key: &str| match fs::read_to_string(root.join(key)) {
            Ok(s) => Ok(s.trim().to_owned()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        };
        let token = read("token")?;
        let chat = read("chat")?;
        if token.is_empty() && chat.is_empty() {
            return Ok(None);
        }
        ensure!(
            !token.is_empty() && !chat.is_empty(),
            "both Telegram keys must be present"
        );
        Ok(Some((token, chat)))
    }

    pub async fn send(&self, message: &str) -> Result<()> {
        let Some((token, chat)) = Self::credentials(Path::new(ROOT))? else {
            return Ok(());
        };
        let response = self
            .http
            .post(format!("https://api.telegram.org/bot{token}/sendMessage"))
            .json(&serde_json::json!({"chat_id":chat,"text":message}))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        ensure!(
            response.status().is_success(),
            "Telegram returned {}",
            response.status()
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_configures_the_same_events_for_every_plan() {
        let deployment = test_support::deploy::controller_deployment().unwrap();
        let pod = deployment.spec.template.spec.unwrap();
        let controller = pod
            .containers
            .iter()
            .find(|c| c.name == "controller")
            .unwrap();
        let configured = controller
            .env
            .iter()
            .flatten()
            .find(|var| var.name == "TELEGRAM_EVENTS")
            .and_then(|var| var.value.as_deref())
            .unwrap();
        let tg = Telegram::configure(configured).unwrap().unwrap();
        assert_eq!(
            tg.events,
            [
                Event::BackupFailed,
                Event::BackupWarning,
                Event::RestoreFailed,
                Event::PruneFailed,
                Event::CheckFailed,
                Event::PlanInvalid
            ]
        );
    }

    #[test]
    fn empty_events_disable_telegram_and_unknown_events_are_rejected() {
        assert!(Telegram::configure("").unwrap().is_none());
        assert!(Telegram::startup("Typo", Path::new(ROOT)).is_err());
    }

    #[test]
    fn optional_credentials_can_be_rotated_without_reading_restic_password() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("restic-password"), "unused").unwrap();
        assert!(Telegram::startup("BackupFailed", root).unwrap().is_some());
        assert!(Telegram::credentials(root).unwrap().is_none());
        fs::write(root.join("token"), "token").unwrap();
        assert!(Telegram::startup("BackupFailed", root).is_err());
        assert!(Telegram::startup("", root).unwrap().is_none());
        fs::write(root.join("chat"), "first\n").unwrap();
        assert_eq!(Telegram::credentials(root).unwrap().unwrap().1, "first");
        fs::write(root.join("chat"), "second").unwrap();
        assert_eq!(Telegram::credentials(root).unwrap().unwrap().1, "second");
    }
}
