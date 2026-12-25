# Fail fast

Reject an error as soon as the component has enough information to explain it. Recheck mutable dependencies before stopping a workload.

## Choose where to check

| When                          | What the component knows                                  | Example                                                                                    |
| ----------------------------- | --------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Controller startup            | Installation settings and controller access               | Reject malformed image references and unknown alert events before starting reconciliation. |
| Plan admission                | Requested spec, referenced resources and API server rules | Compile file patterns and dry-run every generated CronJob.                                 |
| Reconciliation                | Current state of the cluster                              | Check claims and workload policy again after admission.                                    |
| Worker validation             | Mounted files, credentials and repository access          | Open the repository before scanning the source. Check staging capacity before scale-down.  |
| Immediately before scale-down | Current workload identity and ownership                   | Refuse to stop a replaced workload or one whose retention policy changed.                  |

Avoid reading unrelated Secrets or expanding controller permissions just to move a check earlier. A claim waiting for its first consumer can still be usable. Reject a lost claim and let the scheduler handle pending claims.

## Share the rule

Keep parsing independent of I/O. For example, [validation rule compilation](../../crates/operator/src/source/validation.rs) checks glob syntax and sibling names without opening the volume. Admission calls the same compiler the worker uses to prepare its filesystem scan. Report the failing field or operation without including credential values.

A successful check describes one moment. Keep runtime errors and recovery paths even when admission checks the same condition. A controller that cannot start normally should attempt to restore only stops it can prove it owns. Follow the [model checking guide](model-checking.md) when changing this behavior.

## Test the failure boundary

Prove both the rejection and the absence of the unwanted effect. For an invalid maintenance schedule, check that no backup CronJob was created. For a bad password, check that the original workload Pod stayed running. For failed startup during downtime, check that the controller leaves another run's stop marker alone.
