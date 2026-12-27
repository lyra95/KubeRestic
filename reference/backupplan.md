# BackupPlan reference

`BackupPlan` is a namespaced resource in `kuberestic.io/v1alpha1`. Its plural is `backupplans` and its short name is `bplan`. The generated schema lives in `deploy/backupplans.generated.yaml`. The controller performs additional checks against the selected volumes and optional workload and its own settings.

## Required fields

All paths below are relative to `spec`.

| Field        | Value                                                                                                                     |
| ------------ | ------------------------------------------------------------------------------------------------------------------------- |
| `schedule`   | Five-field cron expression. Quote it in YAML.                                                                             |
| `timeZone`   | A time zone such as `Etc/UTC`. Applies to all schedules in the plan.                                                      |
| `source`     | Exactly one of `hostPath` (path and nodeName) or `persistentVolumeClaim` (claimName). See [volume selection](sources.md). |
| `repository` | Exactly one of `hostPath`, `persistentVolumeClaim` or `rclone`. See [repositories](repositories.md).                      |

## Conditional and optional fields

| Field                                                      | Meaning                                                                                                         |
| ---------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| `suspend`                                                  | Defaults to `false`. Set to `true` to pause backups and maintenance.                                            |
| `jobTimeoutSeconds`                                        | 1 to 4294967295. Each backup, prune and check Job defaults to a 24-hour limit (86400 seconds).                  |
| `strategy.quiesce.scaleDown`                               | Requires kind (Deployment or StatefulSet), name, and maxDowntime (1s through 24h).                              |
| `strategy.staging`                                         | Requires method Copy. Optional volume selects emptyDir (default), hostPath, persistentVolumeClaim or ephemeral. |
| `repository.password.shared`                               | Set to `true` for the [shared password](repositories.md). Choose exactly one password source.                   |
| `repository.password.secretRef`                            | A Secret `name` and `key` in the plan namespace.                                                                |
| `repository.rclone.config.hostPath`                        | Existing approved configuration file.                                                                           |
| `repository.rclone.config.secretRef`                       | A Secret `name` and `key` in the plan namespace. Set exactly one of `hostPath` and `secretRef` for rclone.      |
| `hooks.preBackup.image`                                    | Image for the optional [pre-backup hook](sources.md#reject-a-bad-source-early).                                 |
| `hooks.preBackup.command`                                  | Required list containing the executable and optional arguments.                                                 |
| `hooks.preBackup.args`                                     | Optional additional arguments.                                                                                  |
| `hooks.preBackup.timeout`                                  | Duration from 1s through 24h. Defaults to 1m.                                                                   |
| `retention.daily`, `retention.weekly`, `retention.monthly` | Nonnegative counts. At least one must be positive if the block exists.                                          |
| `prune.schedule`                                           | Required when pruning is enabled.                                                                               |
| `prune.maxUnusedPercent`                                   | Integer from 0 through 100. Omit it to use the Restic default.                                                  |
| `check.schedule`                                           | Required when checking is enabled.                                                                              |
| `check.readDataSubsetPercent`                              | Integer from 0 through 100. Omission selects a structure check. See [maintenance](maintenance.md).              |

The controller manages [notifications](notifications.md) for every plan. Application manifests contain no bot tokens or notification routes.

## Status

| Field                | How to read it                                                                                                                                            |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `observedGeneration` | Plan generation associated with the controller's most recent reconciliation of the desired configuration.                                                 |
| `phase`              | Current state or most recent operation result.                                                                                                            |
| `message`            | Configuration error or run summary, often including the worker Pod name.                                                                                  |
| `lastBackupTime`     | Timestamp of the last observed successful backup. A prune, check, or warning does not advance it.                                                         |
| `completedPodUids`   | Processed worker UIDs retained while the Pods are visible, to prevent replaying failures.                                                                 |
| `lastPodUid`         | UID of the last worker processed to completion.                                                                                                           |
| `active`             | The current operation, worker identity, optional workload kind, name and UID, staging flag, deadline in Unix seconds when applicable, and recovery flags. |

A valid idle plan begins in `Ready` or `Suspended`. A staged backup with scale down normally follows this sequence.

```text
Pending → Stopping → Copying → Restoring → Running → Succeeded
```

Omit quiesce to skip stopping and restoring. Omit staging to skip copying. A direct backup with scale down restores after Running. Maintenance skips all three phases. An unsuccessful operation can end in `Warning` or `Failed`. `Invalid` indicates a configuration or reconciliation problem. See [troubleshooting](troubleshooting.md) for diagnostic commands.
