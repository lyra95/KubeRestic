use super::Event;
use anyhow::{Context, Result, ensure};
use std::{env, fs, io::ErrorKind, path::Path, time::Duration};

const ROOT: &str = "/etc/kuberestic/telegram";

const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

fn retry_delay(backoff: Duration, retry_after: Option<u64>) -> Result<Duration> {
    let requested = Duration::from_secs(retry_after.unwrap_or_default());
    ensure!(
        requested <= MAX_RETRY_AFTER,
        "Telegram rate limit exceeds retry budget"
    );
    Ok(backoff.max(requested))
}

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
        self.deliver(
            &format!("https://api.telegram.org/bot{token}/sendMessage"),
            &chat,
            message,
        )
        .await
    }

    async fn deliver(&self, url: &str, chat: &str, message: &str) -> Result<()> {
        let body = serde_json::json!({"chat_id":chat,"text":message});
        let mut retries = RETRY_DELAYS.into_iter();
        loop {
            let delay = match self.http.post(url).json(&body).send().await {
                Ok(response) if response.status().is_success() => return Ok(()),
                Ok(response) => {
                    let status = response.status();
                    let limited = status == reqwest::StatusCode::TOO_MANY_REQUESTS;
                    ensure!(
                        limited || status.is_server_error(),
                        "Telegram returned {status}"
                    );
                    let backoff = retries
                        .next()
                        .with_context(|| format!("Telegram returned {status}"))?;
                    if limited {
                        let data = response
                            .json::<serde_json::Value>()
                            .await
                            .unwrap_or_default();
                        retry_delay(backoff, data["parameters"]["retry_after"].as_u64())?
                    } else {
                        backoff
                    }
                }
                Err(error) => {
                    // Retrying after submission could deliver the same message twice.
                    if !error.is_connect() {
                        return Err(error.without_url().into());
                    }
                    retries.next().ok_or_else(|| error.without_url())?
                }
            };
            tokio::time::sleep(delay).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_respects_backoff_and_caps_wait_time() {
        let backoff = Duration::from_secs(2);
        assert_eq!(retry_delay(backoff, None).unwrap(), backoff);
        assert_eq!(retry_delay(backoff, Some(1)).unwrap(), backoff);
        assert_eq!(retry_delay(backoff, Some(60)).unwrap(), MAX_RETRY_AFTER);
        assert!(retry_delay(backoff, Some(61)).is_err());
    }

    #[tokio::test]
    async fn retries_transient_responses_only() {
        use axum::{Router, http::StatusCode, routing::post};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let tg = Telegram::configure("BackupFailed").unwrap().unwrap();
        for (first, expected) in [
            (StatusCode::BAD_GATEWAY, 2),
            (StatusCode::TOO_MANY_REQUESTS, 2),
            (StatusCode::FORBIDDEN, 1),
            (StatusCode::SERVICE_UNAVAILABLE, 3),
        ] {
            let count = Arc::new(AtomicUsize::new(0));
            let calls = count.clone();
            let app = Router::new().route(
                "/",
                post(move || {
                    let code = if calls.fetch_add(1, Ordering::Relaxed) == 0
                        || first == StatusCode::SERVICE_UNAVAILABLE
                    {
                        first
                    } else {
                        StatusCode::OK
                    };
                    async move { code }
                }),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            let result = tg.deliver(&url, "test", "message").await;
            server.abort();
            assert_eq!(result.is_ok(), expected == 2);
            assert_eq!(count.load(Ordering::Relaxed), expected);
        }
    }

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
