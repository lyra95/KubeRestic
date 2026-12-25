# Configure a repository

Each plan owns one Restic repository URI. Initialize a new repository once, before enabling the plan. For an existing repository, verify access with `restic snapshots` using the original password.

The controller rejects duplicate URI strings across plans, including suspended plans. Use separate repositories for separate plans. Two rclone aliases can still point to the same storage, so check the underlying location too.

## Password and local directory

The controller expects the configured Secret name and the key `restic-password` in each plan namespace, for example `demo/backup-credentials`. The worker reads the password from a file.

```yaml
repository:
  uri: /srv/backups/demo/archive
  passwordSecretRef:
    name: backup-credentials
    key: restic-password
```

A local URI must equal `<LOCAL_REPOSITORY_ROOT>/<namespace>/<plan-name>`. The directory must already exist on the worker node and be writable by the worker. For PVC sources the scheduler chooses the node. Prefer rclone with a Secret unless all eligible nodes provide the same repository and configuration. Keep repositories outside all source trees. A local repository on the same disk is useful for testing but cannot protect against disk loss.

## Remote repository with a Secret

Create a dedicated rclone configuration with an `offsite` remote. Give it access only to the storage needed by your plans. In a trusted shell, create the Secret once from the local file.

```sh
kubectl -n demo create secret generic backup-rclone \
  --from-file=rclone.conf=/secure/path/rclone.conf
```

Use this fragment under `spec`. Choose a new path or supply the exact path to the existing repository.

```yaml
repository:
  uri: rclone:offsite:backups/demo/archive
  passwordSecretRef:
    name: backup-credentials
    key: restic-password
  rclone:
    config:
      secretRef:
        name: backup-rclone
        key: rclone.conf
```

The URI has the form `rclone:<remote>:<path>`. The remote name may contain ASCII letters, digits, underscores, and hyphens. Use a relative path without empty, `.`, or `..` components.

## Remote repository with a node file

Replace only the `rclone` block above if you manage the file on the worker node.

```yaml
rclone:
  config:
    hostPath: /etc/kuberestic/rclone.conf
```

The file must match `RCLONE_CONFIG_PATH` exactly. Choose one source per plan. With either source, the mount is read-only. The worker can still modify the remote repository, and it can read credentials for every remote included in the file. Arrange token renewal outside the worker if your provider requires persistent updates.

## Move an existing backup schedule

Stop the old backup and maintenance schedules for this repository. Wait for active writers to finish. Compare a snapshot listing before and after the first run, then perform a [restore drill](restore.md). Snapshots from other tools remain accessible. Check the [retention scope](maintenance.md) before enabling automatic cleanup.
