use crate::fixture::Fixture;
use kube::ResourceExt;
use serde_json::json;

#[tokio::test]
async fn invalid_job_timeout_leaves_the_plan_and_schedules_unchanged() {
    let fixture = Fixture::start().await;
    for seconds in [-1_i64, 0, i64::from(u32::MAX) + 1] {
        let error = fixture
            .patch(json!({"spec":{"jobTimeoutSeconds":seconds}}))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, kube::Error::Api(e) if e.code == 422 && e.message.contains("jobTimeoutSeconds")),
            "{error}"
        );
        let current = fixture.plans.get(crate::fixture::NAME).await.unwrap();
        assert_eq!(
            current.metadata.generation,
            fixture.created.metadata.generation
        );
        assert!(current.spec.job_timeout_seconds.is_none());
        assert!(fixture.schedules().await.is_empty());
    }

    for seconds in [1, u32::MAX] {
        let plan = fixture
            .patch(json!({"spec":{"jobTimeoutSeconds":seconds}}))
            .await
            .unwrap();
        assert_eq!(plan.spec.job_timeout_seconds.unwrap().get(), seconds);
    }
}

#[tokio::test]
async fn crd_rejects_prune_percent_above_100() {
    let fixture = Fixture::start().await;
    let invalid = json!({"spec":{"prune":{"maxUnusedPercent":101}}});

    let error = fixture.patch(invalid).await.unwrap_err();
    assert!(
        matches!(&error, kube::Error::Api(e) if e.code == 422),
        "{error}"
    );
}

#[tokio::test]
async fn stale_resource_version_cannot_overwrite_controller_changes() {
    let fixture = Fixture::start().await;
    let version = fixture.created.resource_version().unwrap();
    fixture.initialize().await;

    let stale = json!({"metadata":{"resourceVersion":version},"spec":{"suspend":false}});
    let error = fixture.patch(stale).await.unwrap_err();
    assert!(
        matches!(&error, kube::Error::Api(e) if e.code == 409),
        "{error}"
    );
}

#[tokio::test]
async fn repository_requires_one_explicit_password_source() {
    let fixture = Fixture::start().await;
    for password in [
        json!(null),
        json!({"secretRef":null}),
        json!({"shared":true}),
        json!({"secretRef":null,"shared":false}),
    ] {
        let error = fixture
            .patch(json!({"spec":{"repository":{"password":password}}}))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, kube::Error::Api(e) if e.code == 422),
            "{error}"
        );
    }
    fixture
        .patch(json!({"spec":{"repository":{"password":{"secretRef":null,"shared":true}}}}))
        .await
        .unwrap();
}

#[tokio::test]
async fn repository_requires_exactly_one_backend() {
    let fixture = Fixture::start().await;
    for patch in [
        json!({"hostPath":null}),
        json!({"rclone":{"remote":"offsite","path":"archive","config":{"hostPath":"/etc/rclone.conf"}}}),
        json!({"hostPath":null,"rclone":{"remote":"offsite","path":"archive"}}),
        json!({"hostPath":null,"rclone":{"remote":"offsite","path":"archive","config":{}}}),
        json!({"hostPath":null,"persistentVolumeClaim":{"subPath":"archive"}}),
    ] {
        let error = fixture
            .patch(json!({"spec":{"repository":patch}}))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, kube::Error::Api(e) if e.code == 422),
            "{error}"
        );
    }
    fixture
        .patch(json!({"spec":{"repository":{
            "hostPath":null,
            "persistentVolumeClaim":{"claimName":"backups","subPath":"archive"}
        }}}))
        .await
        .unwrap();
}
