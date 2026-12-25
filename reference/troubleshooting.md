# Troubleshoot a run

Start with the plan's `status.message` and the worker Pod. A plan can be `Ready` before it has ever opened its repository.

```sh
kubectl -n demo get bplan archive -o yaml
kubectl -n kuberestic-system logs deployment/kuberestic-controller --tail=100
plan_uid=$(kubectl -n demo get bplan archive -o jsonpath='{.metadata.uid}')
kubectl -n demo get pods -l "kuberestic.io/plan-uid=$plan_uid"
```

Use the Pod name from `status.active.pod` or the list above. For a completed run, check `status.message` before Kubernetes removes the Job history.

```sh
pod=replace-with-worker-pod
kubectl -n demo describe pod "$pod"
kubectl -n demo logs "$pod" -c validate
kubectl -n demo logs "$pod" -c backup
```

Only staged backups have a `copy` init container. Maintenance Pods use `prune` or `check` alone.

## Resolve a volume node affinity conflict

The worker uses one Pod for validation, copying and backup. Source, staging and repository volumes must all be accessible on the same node, even when different containers use them. Check the scheduling message in `status.message` and the Pod events. Use `kubectl -n demo get pvc -o wide` to find the bound volumes and inspect each PV with `kubectl describe pv <volume-name>`. Compare node affinity with any explicit hostPath node.

Two local volumes pinned to different nodes have no common placement. Stopping the application will not move the data. If only staging conflicts, use the default `emptyDir`. Otherwise use a network-backed repository PVC or an rclone remote reachable from the source node. Migrate existing snapshots separately before switching storage. For new claims a compatible StorageClass with `WaitForFirstConsumer` can defer placement until scheduling.

## Find the failing step

| Symptom           | What to inspect                                                                                                                                                                                                                |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `Invalid`         | Check the workload name, volume type, path, selector, time zone, credentials reference, and overlapping repositories. Read the exact error in `status.message`.                                                                |
| `Pending`         | Check Pod events for a missing Secret, a missing host directory, a node label mismatch, or an image pull failure. Check `validate` logs for source errors, insufficient space, Secret access or a failed repository preflight. |
| `Stopping`        | List Pods matching the workload selector. A terminating Pod or an unrelated matching Pod can keep the controller waiting.                                                                                                      |
| `Copying`         | Inspect `kubectl -n demo logs "$pod" -c copy`, free disk space, file permissions, and the copy deadline.                                                                                                                       |
| `Restoring`       | Check workload rollout, application init containers, image pulls, readiness checks, and the controller's access to the API.                                                                                                    |
| `Warning`         | Review the backup log for unreadable files. A partial snapshot can exist. Retention was skipped.                                                                                                                               |
| `Failed`          | Check the operation's container log. If forget failed, the new snapshot may already exist. List snapshots before retrying.                                                                                                     |
| Deletion is stuck | Keep the controller running and restore its permissions. Check the active worker and workload before considering manual intervention.                                                                                          |

## If the application remains stopped

For `strategy.quiesce.scaleDown` the controller records recovery information in `status.active` before stopping the workload. One conditional patch changes the replica count and sets `kuberestic.io/stopped-by` to the worker Pod UID. That marker lets a restarted controller recognize its own operation.

1. Read the plan and workload together. Compare `status.active.workload.uid` to `metadata.uid` and `status.active.podUid` to the stop annotation.
2. Check whether the original worker is still copying. Verify that the application was running before the backup and that an administrator has not intentionally stopped it.
3. Restore controller connectivity and let it reconcile first. If the workload has been replaced or another run owns the marker, investigate the new owner before changing replicas.
4. If the original single-replica writer is still stopped, the backup or copy has ended, and automatic recovery is unavailable, an administrator can restore that specific workload.

```sh
kubectl -n demo get deployment archive -o yaml
kubectl -n demo scale deployment/archive --current-replicas=0 --replicas=1
kubectl -n demo rollout status deployment/archive
```

Check application health and review the failed backup before resuming schedules. An elapsed `maxDowntime` starts recovery when the controller can act. It cannot guarantee availability during a node or control plane outage.

## Worker start timeout

The controller measures `WORKER_START_TIMEOUT` from scheduled Job creation. If the worker has not started when the controller checks after the deadline, it marks the plan failed and deletes that Job so the next schedule can run. The deadline also covers Jobs that cannot create a Pod. It ends when the first worker step starts, including validation. It does not limit backup duration or replace `maxDowntime`.

Read the plan status message and namespace events. Check the scheduler, registry access and volume mounts before retrying. If normal volume attachment or image pulls take longer than ten minutes, increase the timeout in the controller Deployment. For manually created Jobs, inspect and delete the stalled Job yourself.
