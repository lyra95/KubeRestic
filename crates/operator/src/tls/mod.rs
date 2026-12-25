mod certificate;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use certificate::{Certificate, OWNER, issue, load};
use k8s_openapi::{
    ByteString,
    api::{admissionregistration::v1::ValidatingWebhookConfiguration, core::v1::Secret},
};
use kube::{
    Api, Client, ResourceExt,
    api::{Patch, PatchParams, PostParams},
};
use serde_json::json;
use std::time::Duration;
use time::OffsetDateTime;
use tokio::time::sleep;

const SECRET: &str = "kuberestic-tls";
const SERVICE: &str = "kuberestic-controller";
const WEBHOOK: &str = "backupplans.kuberestic.io";
const POLL: Duration = Duration::from_secs(60);

pub struct Manager {
    secrets: Api<Secret>,
    hooks: Api<ValidatingWebhookConfiguration>,
    dns: String,
    managed: bool,
}

pub struct Active {
    pub config: axum_server::tls_rustls::RustlsConfig,
    ca: ByteString,
    version: String,
}

impl Manager {
    pub fn new(client: Client, namespace: &str, managed: bool) -> Self {
        Self {
            secrets: Api::namespaced(client.clone(), namespace),
            hooks: Api::all(client),
            dns: format!("{SERVICE}.{namespace}.svc"),
            managed,
        }
    }

    async fn certificate(&self) -> Result<(Certificate, String)> {
        let now = OffsetDateTime::now_utc();
        let existing = self.secrets.get_opt(SECRET).await?;
        if let Some(secret) = &existing
            && let Some(cert) = load(secret, &self.dns, now, self.managed)?
        {
            return Ok((
                cert,
                secret
                    .resource_version()
                    .context("missing Secret version")?,
            ));
        }
        ensure!(self.managed, "supply the external kuberestic-tls Secret");
        let mut secret = existing.unwrap_or_default();
        secret.metadata.name = Some(SECRET.into());
        secret.annotations_mut().insert(OWNER.into(), "true".into());
        secret.type_ = Some("kubernetes.io/tls".into());
        secret.data = Some(issue(&self.dns, now)?);
        let params = PostParams::default();
        // Create only if absent. Replace uses the version read above to protect concurrent edits.
        let saved = if secret.metadata.resource_version.is_some() {
            self.secrets.replace(SECRET, &params, &secret).await?
        } else {
            self.secrets.create(&params, &secret).await?
        };
        let cert = load(&saved, &self.dns, now, true)?.context("invalid generated certificate")?;
        Ok((
            cert,
            saved.resource_version().context("missing Secret version")?,
        ))
    }

    // Return true only if the API server already had the desired bundle.
    async fn publish(&self, bundle: &ByteString) -> Result<bool> {
        let config = self.hooks.get(SERVICE).await?;
        let hook = config
            .webhooks
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|hook| hook.name == WEBHOOK)
            .context("missing BackupPlan webhook")?;
        if hook.client_config.ca_bundle.as_ref() == Some(bundle) {
            return Ok(true);
        }
        let patch = json!({
            "metadata": { "resourceVersion": config.metadata.resource_version },
            "webhooks": [{
                "name": WEBHOOK,
                "clientConfig": { "caBundle": bundle }
            }]
        });
        self.hooks
            .patch(SERVICE, &PatchParams::default(), &Patch::Strategic(patch))
            .await?;
        Ok(false)
    }

    async fn bootstrap(&self) -> Result<Active> {
        let (cert, version) = self.certificate().await?;
        self.publish(&cert.ca).await?;
        Ok(Active {
            config: cert.config,
            ca: cert.ca,
            version,
        })
    }

    pub async fn initialize(&self) -> Active {
        loop {
            match self.bootstrap().await {
                Ok(active) => return active,
                Err(err) => eprintln!("webhook TLS initialization failed: {err}"),
            }
            sleep(Duration::from_secs(5)).await;
        }
    }

    async fn sync(&self, active: &mut Active) -> Result<()> {
        let (next, version) = self.certificate().await?;
        let bundle = trust_bundle(&active.ca, &next.ca);
        let published = self.publish(&bundle).await?;
        // Leave a full poll interval on each side of the live certificate swap.
        if version != active.version && (next.ca == active.ca || published) {
            active.config.reload_from_config(next.config.get_inner());
            active.ca = next.ca;
            active.version = version;
        }
        Ok(())
    }

    pub async fn refresh(&self, active: &mut Active) {
        loop {
            sleep(POLL).await;
            if let Err(err) = self.sync(active).await {
                eprintln!("webhook TLS refresh failed: {err}");
            }
        }
    }
}

fn trust_bundle(current: &ByteString, next: &ByteString) -> ByteString {
    if current == next {
        return next.clone();
    }
    let mut bundle = current.clone();
    bundle.0.push(b'\n');
    bundle.0.extend_from_slice(&next.0);
    bundle
}
