# Configure a repository

Each plan owns one Restic repository URI. Initialize a new repository once, before enabling the plan. For an existing repository, verify access with `restic snapshots` using the original password.

The controller rejects duplicate URI strings across plans, including suspended plans. Use separate repositories for separate plans. Two rclone aliases can still point to the same storage, so check the underlying location too.

## Shared credentials

The worker reads defaults from the `kuberestic-credentials` Secret in the controller namespace. Create it once. Omit the second file for local repositories only. Keep Telegram and TLS keys separate.

```sh
kubectl -n kuberestic-system create secret generic kuberestic-credentials \
  --from-file=restic-password=/secure/path/password \
  --from-file=rclone.conf=/secure/path/rclone.conf
```

Grant the worker access in each trusted plan namespace. For example, after creating the `demo` namespace, run these commands once.

```sh
kubectl -n demo apply -f deploy/worker/rbac.yaml
kubectl -n kuberestic-system create rolebinding kuberestic-worker-demo \
  --role=kuberestic-credentials --serviceaccount=demo:kuberestic-worker
```

The binding grants access to the **entire Secret**, including every remote in the config. Anyone able to run Pods as that ServiceAccount can access these values. An override does not revoke this permission. For isolated namespaces, omit the second command and provide all required references locally. Remove the binding before deleting or reusing a namespace.

| Plan field                          | Default           | Override                                           |
| ----------------------------------- | ----------------- | -------------------------------------------------- |
| `repository.passwordSecretRef`      | `restic-password` | Secret in the plan namespace                       |
| `repository.rclone` for remote URIs | `rclone.conf`     | Secret in the plan namespace or approved node file |

The two choices are independent. A missing or invalid override fails the run. The worker never falls back to shared credentials for that field. Each Pod keeps the selected files in a private memory volume. Backup validation opens the repository with `restic --no-lock cat config` before scale-down. This checks the password and read access. Later writes can still fail. The upload uses the validated files even if a Secret changes. Check and prune Jobs resolve the same settings when they start.

## Local directory

```yaml
repository:
  uri: /srv/backups/demo/archive
```

A local URI must equal `<LOCAL_REPOSITORY_ROOT>/<namespace>/<plan-name>`. The directory must already exist on the worker node and be writable by the worker. For PVC sources the scheduler chooses the node. Prefer rclone with a Secret unless all eligible nodes provide the same repository and configuration. Keep repositories outside all source trees. A local repository on the same disk is useful for testing but cannot protect against disk loss.

## Remote repository

For shared credentials, define the `offsite` remote in the shared config and supply just the URI.

```yaml
repository:
  uri: rclone:offsite:backups/demo/archive
```

## Plan-specific overrides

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
  uri: rclone:offsite:backups/demo/archive
  passwordSecretRef:
    name: archive-password
    key: password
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

## Change passwords

Changing a Secret alone does not change a Restic repository password. Add a new key with `restic key add` to each affected repository while you can still authenticate. Verify the new password, update the Secret, then verify a new run. Wait for in-flight runs to finish before removing the old key from each repository. Keep an independent recovery copy of the password.
