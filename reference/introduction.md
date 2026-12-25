# KubeRestic

A `BackupPlan` answers four questions. Which volume holds the files? When should the backup run? Can the application keep writing? Where should Restic store the snapshot?

The application team keeps one manifest per volume. The cluster administrator installs the controller once and manages the worker image, worker permissions, and notifications.

## Follow a backup

1. **Resolve the source.** The controller checks the chosen PVC or host directory configuration and any workload selected for shutdown.
2. **Schedule the work.** It creates a backup CronJob and, when requested, separate prune and check CronJobs in the plan namespace.
3. **Prepare the files.** A worker validates the source. The plan can request a shutdown, a staging copy, both, or neither.
4. **Write a snapshot.** Restic backs up the selected directory. After a successful backup the worker applies any retention policy.
5. **Check the result.** The controller records the outcome in `status`. Kubernetes keeps Job logs and Restic keeps the snapshots.

## Pick a starting point

| Goal                                 | Start here                                                            |
| ------------------------------------ | --------------------------------------------------------------------- |
| Try the operator on a test node      | [Installation](installation.md), then [first backup](first-backup.md) |
| Decide how to back up an application | [Sources and strategies](sources.md)                                  |
| Recover a file today                 | [Restore verification](restore.md)                                    |
| Diagnose a stopped application       | [Troubleshooting](troubleshooting.md)                                 |
| Look up a field or a permission      | [BackupPlan](backupplan.md) or [controller settings](controller.md)   |

The examples use a single Linux amd64 node. The API is `v1alpha1`. Check the generated CRD and review changes before upgrading.
