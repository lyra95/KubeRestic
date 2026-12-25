use anyhow::{Context, Result, ensure};
use axum_server::tls_rustls::RustlsConfig;
use k8s_openapi::{ByteString, api::core::v1::Secret};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use rustls::{
    RootCertStore, ServerConfig,
    client::{WebPkiServerVerifier, danger::ServerCertVerifier},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
};
use std::{collections::BTreeMap, sync::Arc};
use time::{Duration, OffsetDateTime};

pub(super) const OWNER: &str = "kuberestic.io/self-signed";
const LIFETIME: Duration = Duration::days(365);
const RENEW_BEFORE: Duration = Duration::days(30);

pub(super) fn issue(dns: &str, now: OffsetDateTime) -> Result<BTreeMap<String, ByteString>> {
    let mut ca = CertificateParams::new(Vec::new())?;
    ca.distinguished_name
        .push(DnType::CommonName, "KubeRestic webhook CA");
    ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    ca.not_before = now - Duration::minutes(5);
    ca.not_after = now + LIFETIME;
    let signer = KeyPair::generate()?;
    let root = ca.self_signed(&signer)?;

    let mut leaf = CertificateParams::new(vec![dns.to_owned()])?;
    leaf.distinguished_name
        .push(DnType::CommonName, "KubeRestic webhook");
    leaf.not_before = ca.not_before;
    leaf.not_after = ca.not_after;
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key = KeyPair::generate()?;
    let cert = leaf.signed_by(&key, &Issuer::new(ca, signer))?;

    Ok(BTreeMap::from([
        ("ca.crt".into(), ByteString(root.pem().into_bytes())),
        ("tls.crt".into(), ByteString(cert.pem().into_bytes())),
        (
            "tls.key".into(),
            ByteString(key.serialize_pem().into_bytes()),
        ),
    ]))
}

pub(super) struct Certificate {
    pub ca: ByteString,
    pub config: RustlsConfig,
}

pub(super) fn load(
    secret: &Secret,
    dns: &str,
    now: OffsetDateTime,
    managed: bool,
) -> Result<Option<Certificate>> {
    let owned = secret
        .metadata
        .annotations
        .as_ref()
        .and_then(|map| map.get(OWNER))
        .is_some_and(|v| v == "true");
    ensure!(
        managed == owned,
        "TLS Secret ownership does not match --self-signed"
    );
    let data = secret.data.as_ref().context("TLS Secret has no data")?;
    let ca = data.get("ca.crt").context("missing ca.crt")?;
    let cert = data.get("tls.crt").context("missing tls.crt")?;
    let key = data.get("tls.key").context("missing tls.key")?;
    let mut roots = RootCertStore::empty();
    for root in CertificateDer::pem_slice_iter(&ca.0) {
        roots.add(root?)?;
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier =
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build()?;
    let chain = CertificateDer::pem_slice_iter(&cert.0).collect::<Result<Vec<_>, _>>()?;
    let (leaf, intermediates) = chain.split_first().context("empty server certificate")?;
    let name = ServerName::try_from(dns)?;
    let verify = |at: OffsetDateTime| -> Result<()> {
        let timestamp = UnixTime::since_unix_epoch(std::time::Duration::from_secs(
            at.unix_timestamp().try_into()?,
        ));
        verifier.verify_server_cert(leaf, intermediates, &name, &[], timestamp)?;
        Ok(())
    };
    if managed && verify(now + RENEW_BEFORE).is_err() {
        return Ok(None);
    }
    verify(now)?;
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(chain, PrivateKeyDer::from_pem_slice(&key.0)?)?;
    Ok(Some(Certificate {
        ca: ca.clone(),
        config: RustlsConfig::from_config(Arc::new(config)),
    }))
}
