# Automatic worker access

The controller defaults to manual worker RBAC. To enable automatic provisioning in a new namespace, install the current CRD and controller RBAC, then grant the controller access in that namespace. For example, for the plan `sample/archive` using shared credentials, run the following commands before creating the plan.

```sh
kubectl -n sample create rolebinding kuberestic-worker-provisioner \
  --clusterrole=kuberestic-worker-provisioner \
  --serviceaccount=kuberestic-system:kuberestic-controller
kubectl -n kuberestic-system create rolebinding archive-credentials \
  --role=kuberestic-credentials --serviceaccount=sample:kuberestic-worker.archive
kubectl -n kuberestic-system set env deployment/kuberestic-controller \
  MANAGED_WORKER_NAMESPACES=sample
```

Omit the credentials binding when all credentials are local. Specify the full comma-separated namespace list without whitespace. Use `ROLLBACK_WORKER_NAMESPACES` only for the explicit rollback procedure below. Both variables default to empty. The controller checks its provisioning permissions at startup. The stock installation grants controller workload and scheduling access cluster-wide. A namespace-restricted installation must supply those grants separately.

## Goal and trust boundary

In a namespace approved by the installer, an application author submits only a BackupPlan. No RBAC resources appear in the application directory. The plan cannot choose a ServiceAccount, a role, a binding subject, or whether access is managed. Keep the current manual installation as the default.

The installer makes three independent decisions.

| Decision                                        | Installation resource                                                                                                                                                                        |
| ----------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Which namespaces may use automatic provisioning | An explicit list in the controller configuration, empty by default. Reject malformed names, the operator namespace and system namespaces at startup. Never infer approval from a plan label. |
| Which workloads the controller may change       | Admin-maintained namespace RoleBindings for workload access and scheduling. Move these out of application overlays. Recovery must retain access to workloads already stopped.                |
| Which workers can read shared credentials       | Admin-maintained RoleBinding in the controller namespace. List approved worker identities explicitly. Plans without that grant must supply local references for every credential they need.  |

The installer must trust plan writers with the permitted host paths, namespace Secrets and scheduled Pods. Anyone who can start a Pod under a granted identity may use its permissions. Restrict those permissions independently of who can create plans.

## Managed identity

Use one ServiceAccount and one RoleBinding per plan in its own namespace. Use the same deterministic name for both, for example `kuberestic-worker.archive` for plan `archive`. Validate the derived name against both Kubernetes resource types during admission. Reject a name that will not fit. Do not truncate it. Existing manual namespaces keep `kuberestic-worker`.

The binding has exactly one local ServiceAccount subject and references the existing `kuberestic-worker` ClusterRole. That role allows get on BackupPlans in that namespace. Separate identities isolate lifecycle and shared grants, but this role still permits reading other plans by name. Disable automatic token mounting on generated accounts and retain the explicit token projection used by the worker. Hooks must never receive that token.

Use the persisted BackupPlan UID in a controller owner reference on each object. Do not set blockOwnerDeletion. Never adopt an existing object by name or label alone. Reject a terminating object, a different owner UID or an unexpected binding or account configuration. On a create conflict, check the winner on the next reconciliation. A missing owned object can be recreated. Unexpected drift requires administrator action.

Each plan owns its own pair. Deleting one plan cannot remove another plan's account. Keep the existing recovery finalizer and let Kubernetes garbage collection remove the pair after plan deletion. A same-name replacement must wait for old objects to disappear. The shared credential grant is independent and name-based. Remove that grant before reusing a name for a different trust domain.

## Permissions

At installation, grant the controller get on the single ClusterRole named `kuberestic-worker` through a ClusterRoleBinding with a resourceNames restriction on its role. Check the exact rules before using the role. Grant the controller get and create on ServiceAccounts and RoleBindings only inside approved namespaces. Do not grant update, patch, delete, wildcard bind, escalate, impersonate or Secret reads for provisioning. The controller already needs get on BackupPlans. Kubernetes checks that it can grant the referenced role. If an installation requires explicit bind, scope it to the worker ClusterRole by name.

Kubernetes [RBAC](https://kubernetes.io/docs/reference/access-authn-authz/rbac/) cannot restrict top-level create by resourceNames. Restrict the namespaces using RoleBindings. For stronger isolation, use an administrator-owned admission policy to restrict controller-created accounts and bindings to the expected names, owners, subjects and roleRef. Granting create across all namespaces is outside this configuration.

Keep the shared credential binding under installer control. A namespaced plan cannot own an object in another namespace under [Kubernetes garbage collection](https://kubernetes.io/docs/concepts/architecture/garbage-collection/). Never create a cross-namespace grant on demand. The operator must not gain permission to read the shared Secret to provision a worker.

## Validation and reconciliation

1. Parse installation policy once. Derive the worker identity in one place and reuse it for access reviews, job templates and worker start timeout checks.
   Record managed mode in controller-owned plan status before provisioning. If approval is withdrawn, block new runs and remove schedules for previously managed plans. Preserve recovery access. Never fall back to the manual account based on list removal alone. Require an explicit installer rollback setting for that namespace and verify the manual account and grants before clearing the status marker. Reject overlapping managed and rollback lists at startup.
2. At admission, validate the spec, mutable source, workload and repository constraints. Inspect existing access objects. For missing managed objects, dry-run their creation through the API server. Use the admission request UID only for dry-run owner references on create. Never persist resources from the webhook, including for server-side dry runs.
3. Verify independent shared access with a SubjectAccessReview for the intended principal when defaults are needed. Do not rely on a future local binding for that grant. For a missing local binding, verify the ClusterRole grants the expected access and dry-run the binding. Require the actual BackupPlan read review when the binding exists. Dry-run every generated CronJob before accepting the plan. A dry-run binding cannot make a subsequent authorization review succeed.
4. Reconcile an active run or deletion first. For an idle plan, repeat validation and preflight before creating missing access objects. Create the account before the binding. Re-read both and require real authorization reviews before publishing any schedules, including suspended schedules. A successful dry run cannot guarantee a later write.
5. If a write is interrupted, keep owned partial resources for the next reconciliation. Retry transient API failures on the reconciliation queue. Do not grant work during RBAC propagation. Bound the wait and surface persistent denial as Invalid. Withhold or remove existing schedules on confirmed access loss. A started worker still needs the controller grant before processing.
6. Before scale-down, recheck live access, workload identity, stop ownership and source. This path must never provision access. If access disappears during downtime, abort the run and restore the owned workload first. Do not make recovery or finalizer cleanup depend on healthy worker RBAC.

Keep resource resolution, access inspection and access creation separate. The webhook and the final pre-stop check must not call a mutating helper. In manual mode preserve the existing rejection when the worker account or a required permission is absent.

## Rollout and rollback

Migrate one namespace at a time. Pause every plan in it, finish active runs and check that no workload carries a stop marker. Install namespace controller permissions centrally, including access to the intended worker ClusterRole for validation. Add shared grants for the new identities if needed. Keep old grants until the new setup passes verification.

Enable managed mode for that namespace. Confirm the owned accounts, bindings, effective access and suspended CronJob templates. Resume one plan, verify a backup and an isolated restore, then remove obsolete manual worker bindings and accounts after old Jobs have drained. Keep controller permissions independent of this cleanup. Remove the application-level worker import only after its controller grants are installed centrally.

To roll back, pause and drain, reinstate the manual worker and its grants, move the namespace from the managed list to the rollback list and verify all job templates before resuming. Remove the rollback setting once all managed status markers are cleared. Remove unused shared grants explicitly. Never remove controller workload access while recovery is pending.

## Acceptance tests

- A denied namespace, invalid maintenance schedule, missing shared permission, missing worker role or rejected binding creates no persisted access objects or schedules. A successful server-side dry run also persists nothing.
- A plan with local credentials succeeds without permission to read controller Secrets. A worker gets no access to Telegram credentials.
- A crash between account and binding creation converges without duplicates. A foreign account, foreign binding, stale UID or competing create never causes adoption or mutation of the foreign object.
- Two plans in one namespace retain independent access through suspend, deletion and same-name recreation. Removing the local binding alone cannot confer shared access.
- During delayed RBAC propagation no Job receives a grant. Revocation before scale-down leaves the original Pod running. Revocation during downtime cannot block recovery or finalization.
- Removing namespace approval blocks new runs without switching identities. Only an explicit rollback with valid manual grants clears managed status.
- Manual mode keeps existing admission behavior. Test real authorization, dry runs and garbage collection in kind. Use the recovery model for any change to active-run ordering.
