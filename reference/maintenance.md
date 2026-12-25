# Keep and verify snapshots

Three operations control the age, storage cost, and integrity of a repository. Each is optional. Configure them under the plan's `spec`.

```yaml
retention:
  daily: 7
  weekly: 4
  monthly: 6
prune:
  schedule: "0 6 * * 0"
  maxUnusedPercent: 5
check:
  schedule: "0 7 * * 1"
  readDataSubsetPercent: 100
```

In this example, pruning runs on Sunday and verification on Monday. Both use the plan's time zone. Leave enough time between operations for large repositories.

## Retention chooses snapshots

After a successful backup, the worker invokes `restic forget` for host `kuberestic` and tag `backup-plan=<namespace>/<plan-name>`. The example keeps daily, weekly, and monthly recovery points together. One snapshot can satisfy several rules. The counts describe calendar buckets with snapshots, so the number kept may differ from the sum.

Restic can keep the oldest snapshot while there are too few time buckets to satisfy the policy. See [Restic's retention rules](https://restic.readthedocs.io/en/stable/060_forget.html) for details.

At least one count must be positive when `retention` is present. Omitting it disables automatic expiration. Backup warnings and failures skip the retention step. Renaming a plan changes the tag. Reusing the same namespace and name with the same repository can include earlier snapshots matching both filters.

## Prune reclaims space

Restic stores data in packs. If a pack still contains useful data, reclaiming its unused portion may require downloading and rewriting it. `maxUnusedPercent` controls the amount of unused data that Restic may leave after pruning. Lower values can increase I/O. Omit the field to use the Restic default.

Prune operates on the entire repository. It does not stop the application or mount the source.

## Check verifies integrity

| `readDataSubsetPercent` | Restic behavior                                                                  |
| ----------------------- | -------------------------------------------------------------------------------- |
| Omitted or `0`          | Check the repository structure.                                                  |
| `1` through `99`        | Also read a random percentage of data packs. Repeated samples can overlap.       |
| `100`                   | Read all packs with `--read-data`. Budget for a full download on remote storage. |

A check covers the whole repository regardless of plan tags. Use a [restore drill](restore.md) to verify that the data also works with your application.
