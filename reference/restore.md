# Verify a restore

A successful Job tells you that the worker finished. A restore drill shows whether you can recover the data with the credentials and tools you have.

## Restore the example file

In a trusted shell on the test node, select the repository from the [first backup](first-backup.md). Always restore into a new directory. These commands use the plan's host and tag to select the most recent matching snapshot.

```sh
set -eu
export RESTIC_REPOSITORY=/srv/backups/demo/archive
export RESTIC_PASSWORD_FILE=/root/restic-demo.password
tag=backup-plan=demo/archive
restic snapshots --host kuberestic --tag "$tag"
target=$(mktemp -d)
restic restore latest --host kuberestic --tag "$tag" --verify --target "$target"
cmp /srv/apps/demo/data/note.txt "$target/source/note.txt"
cat "$target/source/note.txt"
```

A successful `cmp` exits silently. The final line should print `first backup`.

| Strategy | Snapshot path        | File in the restore directory |
| -------- | -------------------- | ----------------------------- |
| Direct   | `/source`            | `source/note.txt`             |
| Copy     | `/snapshots/archive` | `snapshots/archive/note.txt`  |

For another plan, substitute its namespace, name, and repository. For rclone, set `RCLONE_CONFIG` to the corresponding configuration file. Select an explicit snapshot ID when you need a particular recovery point.

## Compare the current directory with a snapshot

For the direct backup above, preview the changes that restoring the snapshot would make to the source. Keep `--dry-run` in the command. Without it, `--delete` can remove files created since the backup.

```sh
restic restore latest:/source --host kuberestic --tag "$tag" \
  --target /srv/apps/demo/data --dry-run --delete -vv
```

For a staged plan named `archive`, use `latest:/snapshots/archive` instead. The preview reports files present only in the current directory as deletions. It can exit successfully even when differences exist. Review the output and account for writes since the snapshot. To check the repository data itself, use `restic check --read-data`.

## Return data to an application

1. [Suspend the plan](operations.md) and let active work finish. Stop every process writing to the source.
2. Preserve the current data in a separate location. Check ownership, permissions, and the restored directory layout.
3. Restore related files together. For example, keep a SQLite database and its journal files from the same snapshot.
4. Start the application. Verify a real operation such as opening a document or fetching a repository. Resume the plan only after that check succeeds.

The controller's `Restoring` phase means it is bringing the workload back online during a backup. File recovery uses the Restic CLI.

## Finish the exercise

To stop the demo, delete its plan first and wait for the controller to clean up the CronJob. Then remove the sample Deployment. The repository, test data, password file, Secret, and restored copy remain available for inspection.

```sh
kubectl -n demo delete bplan archive --wait=true
kubectl -n demo delete deployment archive
kubectl -n kuberestic-system delete rolebinding kuberestic-worker-demo
```
