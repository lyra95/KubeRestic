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

Omit `RCLONE_CONFIG_PATH` to disable node files. The Telegram volume separately references `backup-credentials`. If you change the operator namespace, update the RoleBindings and ServiceAccount subjects accordingly.

## Access granted by the manifests

The controller lists and watches BackupPlans across the cluster. It checks these permissions at startup. The cluster-wide role also allows reading named nodes, creating SubjectAccessReviews and reading and patching the `kuberestic-controller` validating webhook configuration.

A Role in the controller namespace permits reading and updating the `kuberestic-tls` Secret and creating Secrets in that namespace. In external TLS mode you can remove the create and update verbs.

### Enable a plan namespace

Use the [offline CLI](cli.md) or the checked-in manifest. Apply these grants as an administrator before creating plans. Replace `demo` with the target namespace. If you changed the controller namespace, update the controller ServiceAccount subjects in the RoleBindings.

```sh
kubectl -n demo apply -f deploy/namespace-rbac.generated.yaml
```

The controller RoleBinding grants `kuberestic-plan-controller` in this namespace. The controller can read and patch plans, update status, inspect worker accounts, Pods and PVCs, manage CronJobs and get and delete Jobs for [worker start timeout cleanup](troubleshooting.md#worker-start-timeout). Creating CronJobs can indirectly grant access to mounted data. Allow only trusted administrators to write plans and modify worker Jobs.

The controller creates SubjectAccessReviews for the worker identity and its ServiceAccount groups. It checks whether the worker can read this plan. This authorizes the controller to query permissions for other identities. It does not grant access to Secret contents.

The same manifest creates the worker account. Its RoleBinding grants the local `kuberestic-worker` ServiceAccount only `get` on BackupPlans there. Workers mount explicit Secret references from the plan namespace without additional API permissions. Plan authors can select Secret keys in their namespace for the worker to mount. Restrict plan creation and updates to administrators trusted with those Secrets. Keep Telegram credentials in the controller namespace.

### Grant access to a workload

Only plans with `strategy.quiesce.scaleDown` need workload permissions. Use the [Deployment](https://github.com/lyra95/KubeRestic/blob/main/examples/advanced/deployment/backup-rbac.generated.yaml) or [StatefulSet](https://github.com/lyra95/KubeRestic/blob/main/examples/advanced/statefulset/backup-rbac.generated.yaml) example. Generate a distinct Role and RoleBinding per plan and verify that `resourceNames` matches the workload name. Apply both in the plan namespace before creating the plan. The controller patches replicas and the ownership annotation together. Kubernetes grants patch access to the whole named workload.

When upgrading, install the namespace and workload grants before replacing the old cluster-wide permissions. Suspend plans and wait for running Jobs and recovery to finish first. Keep these grants until recovery and plan deletion finish. Removing a plan does not remove administrator-owned RBAC.

## Trust boundaries

The operator excludes its own namespace and names beginning with `kube-`. It trusts plan authors to select host paths, coordinate other writers and keep repositories separate. Source mounts are read-only. Repository and host staging paths are writable. Review [source and staging precautions](sources.md) before granting access.

When upgrading from the shared worker namespace, pause plans and finish recovery with the old controller first. Remove old plans and verify their CronJobs are gone before replacing the CRD. Remove obsolete worker bindings, configure namespace credentials, and recreate plans using the new schema. Keep the original passwords and repository data.

Follow the [password migration steps](repositories.md#upgrade-existing-plans) for every existing plan. The controller no longer uses `CREDENTIAL_SECRET` or `RCLONE_CONFIG_SECRET` to restrict names. Review who can edit plans before upgrading.

## Migrate per-plan worker accounts

Suspend all plans and wait for active Jobs and workload recovery to finish with the old controller. Install the namespace and workload grants above before upgrading. Remove obsolete provisioning grants and controller environment settings. Verify the suspended CronJobs use `kuberestic-worker` before retiring old per-plan accounts and bindings. Resume schedules only after checking worker access.
