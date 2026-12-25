# Choose a source and strategy

Select exactly one volume. Backups read the entire volume, including files outside a container's `subPath`. A live backup needs no workload reference.

## Select a source

Use an existing claim in the plan namespace. Specify the actual PVC name even when a StatefulSet created it from a claim template.

```yaml
source:
  persistentVolumeClaim:
    claimName: data-postgres-0
```

Only filesystem volumes with ReadWriteOnce, ReadOnlyMany or ReadWriteMany access are supported. The worker mounts the source read-only before shutdown. ReadWriteOncePod prevents this. ReadWriteOnce may require scheduling the worker on the writer's node. Verify storage topology before enabling a plan. If attachment blocks, the controller cannot proceed to shutdown.

Alternatively, select an existing host directory by absolute path and Kubernetes node name.

```yaml
source:
  hostPath:
    nodeName: worker-1
    path: /srv/apps/wordpress
```

> **Host access requires trusted administrators.** There is no source path allowlist. A plan can expose host files and a staging directory permits writes. Check permissions, symlinks, nested mounts, and node placement. The same path on a different node can contain unrelated data. Keep data, staging, and the repository physically separate.

## Choose a strategy

| Quiesce    | Staging | Behavior                                                                             |
| ---------- | ------- | ------------------------------------------------------------------------------------ |
| Omitted    | Omitted | Read the live volume directly. Omit `strategy` entirely.                             |
| Omitted    | Copy    | Copy live files before uploading. Concurrent writes can leave the copy inconsistent. |
| Scale down | Omitted | Keep the writer stopped while the worker backs up the source directly.               |
| Scale down | Copy    | Stop the writer for the copy, restore it, then grant the upload.                     |

```yaml
strategy:
  quiesce:
    scaleDown:
      kind: StatefulSet
      name: postgres
      maxDowntime: 5m
  staging:
    method: Copy
```

Use `Deployment` or `StatefulSet` in the plan namespace. The workload must have one replica, a nonempty `matchLabels` selector without expressions, and a container mounting the selected volume. For a StatefulSet claim template, use the PVC corresponding to the first ordinal. A StatefulSet with `whenScaled: Delete` is rejected because scaling could delete its claims.

The controller waits for matching Pods to disappear before granting the copy or direct backup. It restores only the workload it stopped. Coordinate other writers, autoscalers and GitOps replica updates independently. Check that the application shuts down cleanly. The downtime limit triggers recovery. API outages, termination delays and slow startup can extend actual downtime.

## Choose temporary storage

Copy defaults to a Pod-local `emptyDir`. Set one `strategy.staging.volume` per plan to override it.

```yaml
strategy:
  staging:
    method: Copy
    volume:
      emptyDir:
        sizeLimit: 10Gi
```

Alternatively, supply one of these objects under `volume`.

```yaml
persistentVolumeClaim:
  claimName: scratch
```

```yaml
hostPath:
  path: /mnt/ssd/backup-staging
  type: DirectoryOrCreate
```

```yaml
ephemeral:
  volumeClaimTemplate:
    spec:
      storageClassName: local-path
      accessModes: [ReadWriteOnce]
      resources:
        requests:
          storage: 100Gi
```

Staging must be writable. The operator rejects the same claim or overlapping host paths for source and staging. Kubernetes mounts a separate `<plan UID>/<worker Pod UID>` subdirectory for each run. Set a positive `emptyDir.sizeLimit` or omit the limit. Before shutdown the worker compares the sum of file lengths with the limit and available filesystem space. Sparse files and hard links can make this estimate larger than the copy. The worker then copies with `cp -a`, validates the result and removes the staged data on normal exit. Allow space for filesystem overhead and quotas. Inspect persistent staging for empty directories and leftovers after crashes. Never reuse an active run's directory.

## Reject a bad source early

Validation paths are relative to the volume root. Admission checks glob syntax and requires each sibling directory to be a single name. The worker checks the actual files before scale-down. The worker always rejects an empty directory. Entries in these lists are checks, not filters on what gets backed up.

```yaml
validation:
  nonEmptyFiles:
    - index.html
  directories:
    - images
  anyFiles:
    - "images/**/*.jpg"
    - "images/**/*.png"
```

Each `nonEmptyFiles` pattern needs a nonempty file and each `directories` pattern needs a directory. One nonempty file matching any `anyFiles` pattern is enough. Only `anyFiles` ignores case. A single `*` stays within one directory level. Use `**` for a recursive match.

For a static website, require an assets directory beside **every** matching page one level below the root.

```yaml
validation:
  collections:
    - file: "*/index.html"
      siblingDirectories:
        - assets
```

This check fails if no collection matches, a collection is empty, or any matching page lacks its own `assets` directory. The validator does not follow symlinks during traversal.
