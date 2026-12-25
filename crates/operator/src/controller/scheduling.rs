use k8s_openapi::api::core::v1::Pod;
use kube::ResourceExt;

pub fn blocker(pod: &Pod) -> Option<String> {
    let status = pod.status.as_ref()?;
    let name = pod.name_any();
    if status
        .init_container_statuses
        .iter()
        .flatten()
        .any(|container| {
            container.name == "validate"
                && container
                    .state
                    .as_ref()
                    .is_some_and(|s| s.running.is_some())
        })
    {
        return None;
    }
    if let Some(condition) = status
        .conditions
        .iter()
        .flatten()
        .find(|c| c.type_ == "PodScheduled" && c.status == "False")
    {
        let detail = condition
            .message
            .as_deref()
            .or(condition.reason.as_deref())
            .unwrap_or("unschedulable");
        let lower = detail.to_ascii_lowercase();
        let hint = if lower.contains("volume node affinity") || lower.contains("volume affinity") {
            " All volumes must be accessible on one node. Check PV node affinity, use emptyDir for staging or a network PVC or rclone for the repository."
        } else {
            " Check the Pod events and node constraints."
        };
        return Some(format!(
            "Worker Pod {name} cannot be scheduled: {detail}.{hint}"
        ));
    }
    for container in status
        .init_container_statuses
        .iter()
        .chain(status.container_statuses.iter())
        .flatten()
    {
        if let Some(waiting) = container.state.as_ref().and_then(|s| s.waiting.as_ref()) {
            let reason = waiting.reason.as_deref().unwrap_or("Waiting");
            let hint = match reason {
                "ImagePullBackOff" | "ErrImagePull" | "InvalidImageName" => {
                    "Check WORKER_IMAGE and registry access."
                }
                "ContainerCreating" | "PodInitializing" => {
                    "Check Pod events for volume mount or image pull errors."
                }
                _ => "Check Pod events.",
            };
            return Some(format!(
                "Worker Pod {name} container {}: {reason}. {hint}",
                container.name
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scheduling_guidance_depends_on_the_reported_cause() {
        for (detail, volume) in [
            ("1 node(s) had volume node affinity conflict", true),
            ("Insufficient cpu", false),
        ] {
            let pod = serde_json::from_value(json!({
                "metadata": {"name":"worker"},
                "status": {"conditions":[{
                    "type":"PodScheduled",
                    "status":"False",
                    "reason":"Unschedulable",
                    "message":detail
                }]}
            }))
            .unwrap();
            let message = blocker(&pod).unwrap();
            assert!(message.contains(detail));
            assert_eq!(message.contains("rclone"), volume);
        }
    }
}
