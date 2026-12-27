# Configure a repository

Each plan owns one Restic repository. Choose exactly one storage backend under `spec.repository`.

| Backend                 | Required fields            | Optional fields |
| ----------------------- | -------------------------- | --------------- |
| `hostPath`              | `path`, `nodeName`         | None            |
| `persistentVolumeClaim` | `claimName`                | `subPath`       |
| `rclone`                | `remote`, `path`, `config` | None            |

Every backend requires `repository.password`. Choose exactly one source. Set `shared: true` to use the controller namespace Secret or set `secretRef` to a Secret name and key in the plan namespace. The API rejects an empty password selection, `shared: false` and plans that specify both sources. KubeRestic uses rclone for all remote storage. Direct Restic backend addresses such as `s3:` and `sftp:` are unsupported.

Initialize a new repository once, before enabling the plan. For an existing repository, verify access with `restic snapshots` using the original password.

The controller rejects identical or nested repository paths on the same node, namespaced claim, or rclone remote name, including suspended plans. Two rclone aliases can still point to the same storage, so check the underlying location too.

## Upgrade existing plans

Before replacing the CRD and controller, save the plan manifests, suspend the plans and wait for active Jobs and workload recovery to finish. Delete the old plans while the old controller can still process their finalizers. Keep the original passwords and repository data.

In each saved manifest, move `repository.passwordSecretRef` to `repository.password.secretRef`. If the plan used the shared password, set `repository.password.shared: true`. Check the [rclone configuration](#remote-repository) as well. Recreate the suspended plans after upgrading and verify access to existing snapshots before resuming schedules.

### Plans that use `repository.uri`

For a node directory, copy the old path to `hostPath.path` and set `hostPath.nodeName` to the node holding the data. For `rclone:offsite:backups/demo/archive`, set `rclone.remote` to `offsite` and `rclone.path` to `backups/demo/archive`.

## Shared credentials

When `repository.password.shared` is `true`, the worker reads `restic-password` from the `kuberestic-credentials` Secret in the controller namespace. Store only the Restic password in this Secret.

```sh
kubectl -n kuberestic-system create secret generic kuberestic-credentials \
  --from-file=restic-password=/secure/path/password
```

Grant the worker access in each trusted plan namespace. For example, after creating the `demo` namespace, run these commands once.

```sh
kubectl -n demo apply -f deploy/worker/rbac.yaml
kubectl -n kuberestic-system create rolebinding kuberestic-worker-demo \
  --role=kuberestic-credentials --serviceaccount=demo:kuberestic-worker
```

The binding grants access to the **entire Secret**. Anyone able to run Pods as that ServiceAccount can access every key. Setting `password.secretRef` does not revoke this permission. For isolated namespaces, omit the second command and supply a local password Secret. Remove the binding before deleting or reusing a namespace.

A missing or invalid local password fails the run. The worker never falls back to the shared password. Each Pod keeps its credentials in a private memory volume. Backup validation prepares credentials and opens the repository with `restic --no-lock cat config` before scanning the source. These two steps share a two-minute timeout. This checks the password and read access. For filesystem repositories and staging, the worker also creates, writes and removes a temporary file before scale-down. Remote writes and permissions on individual files remain untested. The upload uses the validated files even if a Secret changes. Check and prune Jobs resolve the same settings when they start.

## Local directory

```yaml
repository:
  password:
    shared: true
  hostPath:
    path: /srv/backups/demo/archive
    nodeName: worker-1
```

The path must equal `<LOCAL_REPOSITORY_ROOT>/<namespace>/<plan-name>`. Create a writable directory on the named node. Backup and maintenance Pods run on that node. A hostPath source must use the same node. Keep the repository outside source and staging directories. Storing backups on the source disk leaves them vulnerable to disk failure.

## Persistent volume claim

```yaml
repository:
  password:
    shared: true
  persistentVolumeClaim:
    claimName: backups
    subPath: websites/nginx
```

Use an existing writable filesystem PVC in the plan namespace with ReadWriteOnce or ReadWriteMany access. Use separate claims for the source, staging and repository. All volumes must be mountable together on the worker node. Incompatible volume topology can leave the Pod pending.

Initialize Restic in the selected directory. Omit `subPath` to use the claim root. To share a claim across plans, choose disjoint subdirectories. Paths are relative and may contain ASCII letters, digits, spaces, hyphens, underscores and periods. Empty components, `.` and `..` are invalid.

## Remote repository

Set exactly one of `rclone.config.secretRef` and `rclone.config.hostPath`. The API rejects plans that omit `config`.

Before upgrading, update every plan that used the shared rclone configuration. Copy the required remote settings into a Secret in the plan namespace or use an approved node file. Set `config` in each saved manifest. Once all old workers have finished, remove `rclone.conf` from `kuberestic-credentials`.

### Plan namespace Secrets

Create a dedicated rclone configuration with an `offsite` remote. Give it access only to the storage needed by your plans. In a trusted shell, create both Secrets from local files.

```sh
kubectl -n demo create secret generic archive-password \
  --from-file=password=/secure/path/archive-password
kubectl -n demo create secret generic backup-rclone \
  --from-file=rclone.conf=/secure/path/rclone.conf
```

Use this fragment under `spec`. Choose a new path or supply the exact path to the existing repository.

```yaml
repository:
  password:
    secretRef:
      name: archive-password
      key: password
  rclone:
    remote: offsite
    path: backups/demo/archive
    config:
      secretRef:
        name: backup-rclone
        key: rclone.conf
```

The worker builds `rclone:<remote>:<path>` for Restic. The remote name may contain ASCII letters, digits, underscores, and hyphens. Use a relative path without empty, `.`, or `..` components.

## Remote repository with a node file

Replace only the `rclone` block above if you manage the file on the worker node.

```yaml
rclone:
  remote: offsite
  path: backups/demo/archive
  config:
    hostPath: /etc/kuberestic/rclone.conf
```

The file must match `RCLONE_CONFIG_PATH` exactly. Choose one source per plan. With either source, the mount is read-only. The worker can still modify the remote repository, and it can read credentials for every remote included in the file. Arrange token renewal outside the worker if your provider requires persistent updates.

## Move an existing backup schedule

Stop the old backup and maintenance schedules for this repository. Wait for active writers to finish. Compare a snapshot listing before and after the first run, then perform a [restore drill](restore.md). Snapshots from other tools remain accessible. Check the [retention scope](maintenance.md) before enabling automatic cleanup.

## Change passwords

Changing a Secret alone does not change a Restic repository password. Add a new key with `restic key add` to each affected repository while you can still authenticate. Verify the new password, update the Secret, then verify a new run. Wait for in-flight runs to finish before removing the old key from each repository. Keep an independent recovery copy of the password.
