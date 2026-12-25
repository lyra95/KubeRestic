use crate::fixture::Fixture;
use kube::ResourceExt;
use serde_json::json;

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
