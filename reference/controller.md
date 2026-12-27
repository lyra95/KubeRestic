# Controller settings and permissions

Configure the controller in `deploy/deployment.yaml`. These are the example installation values. Each plan supplies its own schedule, time zone, strategy, repository, and retention settings.

The [admission webhook](admission.md) always runs. The Deployment uses `--self-signed` to manage webhook TLS automatically. Omit the flag to supply the `kuberestic-tls` Secret yourself.

## Environment

| Variable                | Supplied value                             | Purpose                                                                        |
| ----------------------- | ------------------------------------------ | ------------------------------------------------------------------------------ |
| `POD_NAMESPACE`         | Pod metadata, normally `kuberestic-system` | Controller namespace. Plans cannot target this namespace.                      |
| `WORKER_IMAGE`          | `localhost/kuberestic:0.1.0`               | Image used by each worker step. Set the controller image to the same build.    |
| `WORKER_START_TIMEOUT`  | `10m` (default)                            | Time allowed for a scheduled worker to start. Use a duration of at least `1s`. |
| `LOCAL_REPOSITORY_ROOT` | `/srv/backups`                             | hostPath repository prefix. Append the namespace and plan name.                |
| `RCLONE_CONFIG_PATH`    | `/etc/kuberestic/rclone.conf`              | Exact file path allowed for rclone on the node.                                |
| `TELEGRAM_EVENTS`       | Six failure and warning events             | Comma-separated [event names](notifications.md).                               |

The controller exits on an invalid namespace, malformed worker image reference, invalid start timeout or invalid storage path. Use absolute paths below `/` without trailing slashes, empty components, `.` or `..`. The worker checks the actual node filesystem at run time. Before exiting on a configuration error in the cluster, the controller attempts to abort interrupted runs and restore workloads that still carry the matching stop marker. This requires API access. Verify recovery before changing controller settings.

Omit `RCLONE_CONFIG_PATH` to disable node files. The Telegram volume separately references `backup-credentials`. Keep it separate from the shared worker Secret. If you change the operator namespace, update the RoleBindings and ServiceAccount subjects accordingly.

## Access granted by the manifests

Before serving admission requests, the controller lists BackupPlan metadata and verifies cluster-wide watch permission with a SelfSubjectAccessReview. It exits if either check fails. It patches finalizers and status, reads PVCs and Pods, manages CronJobs and can patch Deployments and StatefulSets. It can read and patch the `kuberestic-controller` validating webhook configuration. A Role in the controller namespace permits reading and updating only the `kuberestic-tls` Secret. Kubernetes RBAC permits Secret creation throughout that namespace. In external mode you can remove the create and update verbs. Creating CronJobs can indirectly grant access to mounted data. Restrict controller access and only allow trusted administrators to write plans or modify worker Jobs.

The controller can get and delete Jobs across namespaces. It uses these permissions to clean up [stalled scheduled workers](troubleshooting.md#worker-start-timeout).

The controller creates SubjectAccessReviews for the worker identity and its ServiceAccount groups. It checks access to this plan and, only when the shared password is needed, the named credentials Secret. This authorizes the controller to query permissions for other identities. It does not grant access to Secret contents.

By default, install `deploy/worker/rbac.yaml` in each plan namespace. The RoleBinding grants the local `kuberestic-worker` ServiceAccount only `get` on BackupPlans there. For the shared password, bind that ServiceAccount to the `kuberestic-credentials` Role in the controller namespace as shown in the [first backup](first-backup.md). This grants `get` on that single Secret. Workers mount explicit Secret references from the plan namespace without additional API permissions. Plan authors can select Secret keys in their namespace for the worker to mount. Restrict plan creation and updates to administrators trusted with those Secrets. Keep Telegram credentials in the controller namespace.

## Trust boundaries

The operator excludes its own namespace and names beginning with `kube-`. It trusts plan authors to select host paths, coordinate other writers and keep repositories separate. Source mounts are read-only. Repository and host staging paths are writable. Review [source and staging precautions](sources.md) before granting access.

When upgrading from the shared worker namespace, pause plans and finish recovery with the old controller first. Remove old plans and verify their CronJobs are gone before replacing the CRD. Remove obsolete worker bindings, configure namespace credentials, and recreate plans using the new schema. Keep the original passwords and repository data.

Follow the [password migration steps](repositories.md#upgrade-existing-plans) for every existing plan. The controller no longer uses `CREDENTIAL_SECRET` or `RCLONE_CONFIG_SECRET` to restrict names. Review who can edit plans before upgrading. To adopt the shared password, first configure the Secret and the [per-namespace binding](repositories.md#shared-credentials). Verify that the shared password opens each repository before switching to `repository.password.shared: true`.

## Automatic worker access

For trusted namespaces, grant the controller the `kuberestic-worker-provisioner` ClusterRole through a RoleBinding in each namespace and set `MANAGED_WORKER_NAMESPACES` to their comma-separated names. The controller creates `kuberestic-worker.<plan>` as a ServiceAccount and RoleBinding owned by that plan. Grant access to the shared password separately for each account. Removing approval blocks previously managed plans. To return to manual access, pause and drain all plans first, restore manual grants, then move the namespace to `ROLLBACK_WORKER_NAMESPACES` until every plan clears `status.managedWorker`. See the [installation and migration steps](https://github.com/lyra95/KubeRestic/blob/main/docs/worker-access.md).
