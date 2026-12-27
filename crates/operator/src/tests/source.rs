use crate::{
    api::Source,
    fixtures::{example, settings},
};
use serde_json::json;
use test_support::fixtures::wordpress_deployment;

#[test]
fn workload_must_mount_the_exact_source_path() {
    let p = example("advanced/deployment");
    for bad in [
        "/etc",
        "/srv/apps/other",
        "/srv/apps/wordpress/../other",
        "/srv/apps/wordpress-other",
    ] {
        let mut app = wordpress_deployment().unwrap();
        let pod = app.spec.template.spec.as_mut().unwrap();
        let volumes = pod.volumes.as_mut().unwrap();
        volumes[0].host_path.as_mut().unwrap().path = bad.into();
        assert!(
            crate::source::Workload::from(app)
                .validate(&p.spec.source)
                .is_err()
        );
    }
}

#[test]
fn claim_modes_depend_on_write_access() {
    for (mode, access, writable, valid) in [
        ("Block", "ReadWriteOnce", false, false),
        ("Filesystem", "ReadWriteOncePod", false, false),
        ("Filesystem", "ReadOnlyMany", true, false),
        ("Filesystem", "ReadOnlyMany", false, true),
        ("Filesystem", "ReadWriteOnce", true, true),
        ("Filesystem", "ReadWriteMany", true, true),
    ] {
        let claim =
            serde_json::from_value(json!({"volumeMode":mode,"accessModes":[access]})).unwrap();
        assert_eq!(
            crate::api::validation::check_claim(&claim, writable).is_ok(),
            valid
        );
    }
}

#[test]
fn staging_must_be_separate_from_the_source() {
    let mut p = example("advanced/deployment");
    for path in [
        "/srv/apps",
        "/srv/apps/wordpress",
        "/srv/apps/wordpress/tmp",
        "/bad/../tmp",
    ] {
        p.spec.strategy.staging.as_mut().unwrap().volume =
            Some(serde_json::from_value(json!({"hostPath":{"path":path}})).unwrap());
        assert!(settings().check(&p).is_err());
    }
    p.spec.source = Source::PersistentVolumeClaim {
        claim_name: "data".into(),
    };
    p.spec.strategy.staging.as_mut().unwrap().volume = Some(
        serde_json::from_value(json!({"persistentVolumeClaim":{"claimName":"data"}})).unwrap(),
    );
    assert!(settings().check(&p).is_err());
}

#[test]
fn staging_limits_use_kubernetes_quantities() {
    let mut p = example("advanced/deployment");
    for (limit, bytes) in [
        ("1.5Gi", 1_610_612_736),
        ("2M", 2_000_000),
        ("500Ki", 512_000),
    ] {
        p.spec.strategy.staging.as_mut().unwrap().volume =
            Some(serde_json::from_value(json!({"emptyDir":{"sizeLimit":limit}})).unwrap());
        settings().check(&p).unwrap();
        p.spec.strategy.check_staging_limit(bytes).unwrap();
        assert!(p.spec.strategy.check_staging_limit(bytes + 1).is_err());
    }
    for bad in ["0", "-1Gi", "not-a-quantity"] {
        p.spec.strategy.staging.as_mut().unwrap().volume =
            Some(serde_json::from_value(json!({"emptyDir":{"sizeLimit":bad}})).unwrap());
        assert!(settings().check(&p).is_err());
    }
}

#[test]
fn pending_claims_can_wait_for_a_consumer_but_lost_claims_fail() {
    let mut pvc = k8s_openapi::api::core::v1::PersistentVolumeClaim::default();
    pvc.metadata.name = Some("data".into());
    for (phase, valid) in [("Pending", true), ("Bound", true), ("Lost", false)] {
        pvc.status = Some(serde_json::from_value(json!({"phase":phase})).unwrap());
        assert_eq!(crate::source::check_claim_state(&pvc).is_ok(), valid);
    }
}

#[test]
fn explicit_workload_node_must_match_host_source() {
    let p = example("advanced/deployment");
    let mut app = wordpress_deployment().unwrap();
    app.spec.template.spec.as_mut().unwrap().node_name = Some("other".into());
    assert!(
        crate::source::Workload::from(app)
            .validate(&p.spec.source)
            .is_err()
    );
}
