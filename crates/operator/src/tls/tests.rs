use super::{OWNER, issue, load, trust_bundle};
use k8s_openapi::api::core::v1::Secret;
use kube::ResourceExt;
use time::{Duration, OffsetDateTime};

const DNS: &str = "kuberestic-controller.kuberestic-system.svc";

fn managed(now: OffsetDateTime) -> Secret {
    let mut secret = Secret {
        data: Some(issue(DNS, now).unwrap()),
        ..Secret::default()
    };
    secret.annotations_mut().insert(OWNER.into(), "true".into());
    secret
}

#[test]
fn reuse_until_renewal_window_and_recover_after_expiry() {
    let now = OffsetDateTime::now_utc();
    let secret = managed(now);
    let at = |days| load(&secret, DNS, now + Duration::days(days), true).unwrap();
    assert!(at(0).is_some());
    assert!(at(334).is_some());
    assert!(at(336).is_none());
    assert!(at(366).is_none());
    assert_eq!(secret.data.unwrap().len(), 3);
}

#[test]
fn external_certificates_are_never_renewed_or_adopted() {
    let now = OffsetDateTime::now_utc();
    let mut secret = managed(now);
    assert!(load(&secret, DNS, now, false).is_err());
    secret.annotations_mut().clear();
    assert!(load(&secret, DNS, now, true).is_err());
    assert!(
        load(&secret, DNS, now + Duration::days(350), false)
            .unwrap()
            .is_some()
    );
    assert!(load(&secret, DNS, now + Duration::days(366), false).is_err());
}

#[test]
fn reject_invalid_replacements_before_publishing_trust() {
    let now = OffsetDateTime::now_utc();
    let mut secret = managed(now);
    secret.annotations_mut().clear();
    assert!(load(&secret, "wrong.svc", now, false).is_err());
    let other = issue(DNS, now).unwrap();
    for field in ["ca.crt", "tls.key", "tls.crt"] {
        let mut wrong = secret.clone();
        wrong
            .data
            .as_mut()
            .unwrap()
            .insert(field.into(), other[field].clone());
        assert!(load(&wrong, DNS, now, false).is_err(), "{field}");
    }
}

#[test]
fn overlap_trusts_both_chains_then_retires_old_ca() {
    let now = OffsetDateTime::now_utc();
    let mut old = managed(now);
    let mut next = managed(now);
    let current = old.data.as_ref().unwrap()["ca.crt"].clone();
    let replacement = next.data.as_ref().unwrap()["ca.crt"].clone();
    let both = trust_bundle(&current, &replacement);
    for secret in [&mut old, &mut next] {
        secret.annotations_mut().clear();
        secret
            .data
            .as_mut()
            .unwrap()
            .insert("ca.crt".into(), both.clone());
        assert!(load(secret, DNS, now, false).unwrap().is_some());
    }
    old.data
        .as_mut()
        .unwrap()
        .insert("ca.crt".into(), trust_bundle(&replacement, &replacement));
    assert!(load(&old, DNS, now, false).is_err());
}
