# KubeRestic

KubeRestic is a simple, opinionated Kubernetes operator for scheduled Restic backups of filesystem volumes. Each namespaced `BackupPlan` selects one volume. The controller creates backup and maintenance CronJobs in the plan's namespace.

> **Active development.** We do not preserve backward compatibility at this stage. Expect breaking changes between releases.

**[Read the guide](reference/SUMMARY.md)** · [Install](reference/installation.md) · [First backup](reference/first-backup.md) · [API reference](reference/backupplan.md)

## What it backs up

Back up an existing `hostPath` directory or a filesystem PVC. Optionally stop a single-replica Deployment or StatefulSet and copy the data to staging before uploading. [Choose a strategy](reference/sources.md).

Store snapshots in a Restic repository on a node directory, a PVC, or an rclone remote. The operator opens existing repositories before stopping workloads. Use [a Restic password Secret in the plan namespace](reference/repositories.md). Restore files with the [Restic CLI](reference/restore.md).

The controller includes an [admission webhook](reference/admission.md). The default Deployment manages webhook certificates automatically. You can also supply your own TLS Secret.

Use the optional [offline CLI](reference/cli.md) to generate namespace and workload RBAC for review and version control.

## A minimal plan

This plan schedules daily backups at 03:00 UTC. It assumes an existing directory on `worker-1`, an initialized repository, and [worker access](reference/first-backup.md) in `demo`.

```yaml
apiVersion: kuberestic.io/v1alpha1
kind: BackupPlan
metadata:
  name: archive
  namespace: demo
spec:
  schedule: "0 3 * * *"
  timeZone: Etc/UTC
  source:
    hostPath:
      path: /srv/apps/demo/data
      nodeName: worker-1
  repository:
    passwordSecretRef:
      name: backup-password
      key: restic-password
    hostPath:
      path: /srv/backups/demo/archive
      nodeName: worker-1
```

## Examples

Start with the [basic plan](examples/basic/backup.yaml) above. Each [advanced example](examples/README.md) is a standalone plan.

| Goal                                                  | Example                                                        |
| ----------------------------------------------------- | -------------------------------------------------------------- |
| Back up one PVC to another                            | [PVC repository](examples/advanced/pvc-repository/backup.yaml) |
| Send a PVC to an rclone remote                        | [Remote storage](examples/advanced/remote-storage/backup.yaml) |
| Check files and directories before backup             | [Pre-backup hook](examples/advanced/validation/backup.yaml)    |
| Keep snapshots, prune unused data and check integrity | [Maintenance](examples/advanced/maintenance/backup.yaml)       |
| Pause WordPress while copying files                   | [Deployment](examples/advanced/deployment/backup.yaml)         |
| Stage a PostgreSQL data volume                        | [StatefulSet](examples/advanced/statefulset/backup.yaml)       |

## Before you install

- **Scope** — The current image targets Linux amd64. Block volumes and ReadWriteOncePod claims are unsupported.
- **Access** — Grant the controller CronJob access in each plan namespace and patch access to each named workload that backups must stop. Plans can read host data and write to host staging directories. Only trusted administrators should be able to write plans. Review [permissions](reference/controller.md) before installation.
- **Recovery** — Test an isolated restore before relying on a new plan. A repository on the source disk shares its failure risk.

## Contributing

The controller and worker share a Rust binary built with kube-rs. Follow the [development guide](docs/development.md) to build, test, and regenerate the CRD.

## License

KubeRestic is available under the [MIT License](LICENSE).

The container image also includes [Restic](licenses/restic-LICENSE) (BSD-2-Clause) and [rclone](licenses/rclone-COPYING) (MIT). Their notices and the operator license are available in `/usr/share/doc/kuberestic/` inside the image.
