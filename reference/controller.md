# Controller settings and permissions

Configure the controller in `deploy/deployment.yaml`. These are the example installation values. Each plan supplies its own schedule, time zone, strategy, repository, and retention settings.

The [admission webhook](admission.md) always runs. The Deployment uses `--self-signed` to manage webhook TLS automatically. Omit the flag to supply the `kuberestic-tls` Secret yourself.

## Environment

| Variable                | Supplied value                             | Purpose                                                                     |
| ----------------------- | ------------------------------------------ | --------------------------------------------------------------------------- |
| `POD_NAMESPACE`         | Pod metadata, normally `kuberestic-system` | Controller namespace. Plans cannot target this namespace.                   |
| `WORKER_IMAGE`          | `localhost/kuberestic:0.1.0`               | Image used by each worker step. Set the controller image to the same build. |
| `LOCAL_REPOSITORY_ROOT` | `/srv/backups`                             | Local repository prefix. Append the namespace and plan name.                |
| `CREDENTIAL_SECRET`     | `backup-credentials`                       | Allowed Restic password Secret name.                                        |
| `RCLONE_CONFIG_PATH`    | `/etc/kuberestic/rclone.conf`              | Exact file path allowed for rclone on the node.                             |
| `RCLONE_CONFIG_SECRET`  | `backup-rclone`                            | Allowed rclone Secret name.                                                 |
| `TELEGRAM_EVENTS`       | Five failure and warning events            | Comma-separated [event names](notifications.md).                            |

The two rclone settings enable separate choices. Omit a setting to disable that source. The Telegram volume separately references `backup-credentials`. If you rename credentials, verify both the environment settings and volume references. If you change the operator namespace, inspect the ServiceAccount subjects in the rendered ClusterRoleBindings.

## Access granted by the manifests

The controller watches plans cluster-wide. It patches finalizers and status, reads PVCs and Pods, manages CronJobs and can patch Deployments and StatefulSets. It can read and patch the `kuberestic-controller` validating webhook configuration. A Role in the controller namespace permits reading and updating only the `kuberestic-tls` Secret. Kubernetes RBAC permits Secret creation throughout that namespace. In external mode you can remove the create and update verbs. Creating CronJobs can indirectly grant access to mounted data. Restrict controller access and only allow trusted administrators to write plans or modify worker Jobs.

Install `deploy/worker/rbac.yaml` in each plan namespace. The RoleBinding grants the local `kuberestic-worker` ServiceAccount only `get` on BackupPlans there. Password and rclone Secrets also live there. Only the controller mounts Telegram credentials.

## Trust boundaries

The operator excludes its own namespace and names beginning with `kube-`. It trusts plan authors to select host paths, coordinate other writers and keep repositories separate. Source mounts are read-only. Local repository and host staging paths are writable. Review [source and staging precautions](sources.md) before granting access.

When upgrading from the shared worker namespace, pause plans and finish recovery with the old controller first. Remove old plans and verify their CronJobs are gone before replacing the CRD. Remove obsolete worker bindings, configure namespace credentials, and recreate plans using the new schema. Keep the original passwords and repository data.
