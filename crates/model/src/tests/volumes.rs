use super::stateful;
use serde_json::{Value, json};

#[tokio::test]
async fn direct_backup_restores_original_statefulset_even_if_policy_changes() {
    let mut state = stateful();
    state.plan["spec"]["strategy"]["staging"] = Value::Null;
    state.validated_worker().await;
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 0);
    state.reconcile().await;
    assert_eq!(state.phase(), "Running");
    state.worker["status"]["phase"] = json!("Succeeded");
    state.app["spec"]["persistentVolumeClaimRetentionPolicy"] = json!({"whenScaled":"Delete"});
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 1);
    state.app["status"]["observedGeneration"] = json!(6);
    state.reconcile().await;
    assert_eq!(state.phase(), "Succeeded");
}

#[tokio::test]
async fn standalone_claim_with_or_without_copy_never_stops_a_workload() {
    for staged in [false, true] {
        let mut state = stateful();
        state.plan["spec"]["strategy"] = if staged {
            json!({"staging":{"method":"Copy"}})
        } else {
            json!({})
        };
        state.validated_worker().await;
        if staged {
            assert_eq!(state.phase(), "Copying");
            state.complete("copy", 0);
            state.reconcile().await;
        }

        assert_eq!(state.phase(), "Running");
        let source = state.worker["spec"]["volumes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|volume| volume["name"] == "source")
            .unwrap();
        assert_eq!(
            source["persistentVolumeClaim"]["claimName"],
            "data-wordpress-0"
        );
        assert_eq!(state.jobs[0]["metadata"]["namespace"], "wordpress");
        assert_eq!(state.app["metadata"]["generation"], 4);
    }
}
