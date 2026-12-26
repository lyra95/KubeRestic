# Run, pause, and remove plans

Use the plan for configuration and the worker Job for logs. The examples below use the `demo/archive` plan from the [walkthrough](first-backup.md).

## Find the schedules

```sh
kubectl get bplan -A
kubectl -n demo get bplan archive -o yaml
plan_uid=$(kubectl -n demo get bplan archive -o jsonpath='{.metadata.uid}')
kubectl -n demo get cronjobs,jobs,pods -l "kuberestic.io/plan-uid=$plan_uid"
```

Each CronJob is named `kuberestic-<plan-uid>-<operation>`. The name omits the hyphens within the UID to fit the 52-character limit. The label keeps the original UID. The operation is `backup`, `prune`, or `check`. A plan always has a backup schedule when valid. Maintenance schedules exist only when the corresponding blocks are present.

## Limit Job duration

Set `spec.jobTimeoutSeconds` to override the 24-hour default. Kubernetes applies `activeDeadlineSeconds` to each new Job, including startup, validation, copying, upload and retention. Allow enough time for a full repository check. On expiry Kubernetes terminates the worker and marks the Job failed. The controller still recovers any owned stop. The separate `maxDowntime` limit covers the workload interruption.

## Run a Job now

Use an enabled plan. Choose the operation and give the Job a unique name.

```sh
operation=backup
job="archive-$operation-$(date +%s)"
cronjob=$(kubectl -n demo get cronjobs -l "kuberestic.io/plan-uid=$plan_uid,kuberestic.io/operation=$operation" -o name)
kubectl -n demo create job "$job" --from="$cronjob"
kubectl -n demo get "job/$job"
kubectl -n demo logs "job/$job" -c "$operation"
```

The controller grants one worker Pod at a time for a plan. Each CronJob uses `concurrencyPolicy: Forbid` and a 300-second starting deadline. Jobs have `backoffLimit: 0`. A worker can wait up to one hour for a controller grant. A manual Job created from a suspended plan cannot bypass the worker's plan checks.

## Pause or change a plan

Set `spec.suspend: true` in your application manifest, apply it, and wait for `Suspended`. If you need a temporary pause outside Git, use a merge patch.

```sh
kubectl -n demo patch bplan archive --type=merge -p '{"spec":{"suspend":true}}'
kubectl -n demo get bplan archive -w
```

Check that `status.active` is absent before touching live data. A plan change during staging can cancel the copy and trigger workload recovery. A Restic command already running may continue to completion. Reconcile the change with your Git configuration if another controller manages the object.

To resume, set `suspend` to `false` in the manifest and apply it. A recently missed run can become eligible within the CronJob's starting deadline.

## Remove a plan or the operator

Delete the plan while the controller, CRD, and RBAC are still available.

```sh
kubectl -n demo delete bplan archive --wait=true
```

The finalizer lets the controller finish recovery and remove its CronJobs. Files and snapshots in the repository survive plan deletion. Export any Job logs you need before cleanup.

Remove the validating webhook configuration before stopping the controller. Once no workers remain, remove their shared credential RoleBindings in the controller namespace and their local RoleBindings and ServiceAccounts in each plan namespace. For a full uninstall, confirm `kubectl get bplan -A` is empty first. Review the rendered installation and remove only the resources that belong to this installation. The base includes the `kuberestic-system` namespace. Deleting it also removes its Secrets and any other namespaced resources.
