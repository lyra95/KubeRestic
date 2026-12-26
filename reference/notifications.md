# Configure Telegram alerts

The controller uses one Telegram configuration for all plans. Workers receive the Restic credentials they need. Telegram credentials stay in the controller Pod.

## Select events

Edit `TELEGRAM_EVENTS` in `deploy/deployment.yaml`. The supplied manifest selects six failure and warning events.

```yaml
- name: TELEGRAM_EVENTS
  value: BackupFailed,BackupWarning,RestoreFailed,PruneFailed,CheckFailed,PlanInvalid
```

| Event             | When it fires                                                                                                           |
| ----------------- | ----------------------------------------------------------------------------------------------------------------------- |
| `PlanInvalid`     | An existing plan enters Invalid. Repeated failures stay silent until the plan leaves Invalid.                           |
| `BackupFailed`    | The controller records a failed backup run, including preparation or retention failures.                                |
| `BackupWarning`   | The backup container exits with Restic code 3. Some data may be missing.                                                |
| `BackupSucceeded` | A backup run succeeds. Opt in to include this event.                                                                    |
| `RestoreFailed`   | The controller encounters an error during workload coordination or the downtime deadline expires. Inspect the workload. |
| `PruneFailed`     | The prune run fails.                                                                                                    |
| `CheckFailed`     | The repository check fails.                                                                                             |

Apply the edited Deployment to change the event list. Names are case-sensitive. An unknown name prevents controller startup. Removing or emptying the variable disables delivery.

Admission rejections do not change plan status and cannot trigger `PlanInvalid`. Inspect `status.message` for the current cause. When upgrading, apply the updated CRD before the controller and add `PlanInvalid` to any custom event list.

## Supply the credentials

Add the keys `telegram-token` and `telegram-chat` to the `backup-credentials` Secret in the controller namespace through your secret manager. Keep Telegram credentials out of the plan namespaces. The controller mounts only the two Telegram keys and reads them for each selected event. A rotated value takes effect after Kubernetes updates the projected files.

If both keys are absent, delivery stays off. With events enabled, providing only one key prevents startup. An incomplete rotation after startup produces a delivery error. A message contains the namespace, plan name, and event, for example `demo/archive BackupWarning`.

While recovery remains overdue, the controller repeats `RestoreFailed` at most once every 30 minutes. The active run stores the next reminder time in `nextRestoreAlert` across controller restarts. An absent timestamp permits the first alert. Before upgrading from a CRD with `restoreAlerted`, finish active runs and update the CRD before starting the new controller.

Worker failures include the Pod name and, when available, the failing container and exit code. Backup worker exit 90 identifies a successful snapshot followed by failed retention. Inspect the repository before retrying. Raw logs and termination messages stay out of Telegram. Notifications follow the status write to avoid duplicate alerts on write conflicts.

## Early worker failures

A worker Pod already in `Failed` when the controller first observes it triggers the operation's failure event, or `BackupWarning` for exit code 3. Only the current plan generation is considered. On upgrade, retained failed Pods without a recorded completion may trigger a one-time alert. A Pod deleted before observation leaves no Pod status to inspect.

## Detect a missing run

A background queue holds up to 64 alerts. Delivery retries connection failures, HTTP 429 and server errors twice, with one and two second delays. A Telegram retry delay of up to 60 seconds takes precedence. Ambiguous read timeouts are not retried. Delivery is best effort. A full queue drops new alerts, and restarting the controller loses queued messages. Monitor the age of `status.lastBackupTime` externally against each plan's schedule. A successful maintenance run can change `status.phase` without advancing the last successful backup time.
