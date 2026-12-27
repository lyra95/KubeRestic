# BackupPlan examples

Start with [basic](basic/backup.yaml) for the [first backup walkthrough](../reference/first-backup.md). It reads `/srv/apps/demo/data` on `worker-1` directly into the local repository at `/srv/backups/demo/archive`. Use a directory that can be read consistently while the application runs.

Each directory is a standalone Kustomize root. Render one from the repository root to review the plan and namespace.

```sh
kubectl kustomize examples/basic
kubectl kustomize examples/advanced/validation
```

Schedules are active as soon as you apply a plan. Each plan selects a [Restic password](../reference/repositories.md) with `repository.passwordSecretRef`. Create the `backup-password` Secret with a `restic-password` key in the plan namespace unless the example specifies another name or key. Supply the namespace, [worker access and credentials](../reference/first-backup.md), source and initialized Restic repository before applying a plan. Adjust the node name, paths and schedules for your cluster. For a hostPath repository, the repository path must follow `<root>/<namespace>/<plan>`.

Apply `deploy/namespace-rbac.generated.yaml` with `kubectl -n <namespace> apply -f` in each plan namespace first. The Deployment and StatefulSet examples include a `backup-rbac.generated.yaml` that grants the controller access to the named workload. Review the Role and RoleBinding before applying the example. After changing the plan name or scale-down target, [regenerate workload access](../reference/cli.md) with `kuberestic generate plan-rbac -f backup.yaml -o backup-rbac.generated.yaml`. If you move the controller, pass `--controller-namespace` to both RBAC commands.

## Advanced

### [PVC repository](advanced/pvc-repository/backup.yaml)

Back up the live Nginx website from the `website` PVC into the `websites/nginx` directory on the `backups` PVC. Initialize Restic in that directory first. Both claims must be mountable on the same node.

### [Remote storage](advanced/remote-storage/backup.yaml)

Back up an Nginx website from the `website` filesystem PVC. The worker reads the `password` key from `website-credentials` and `rclone.conf` from the `backup-rclone` Secret in the plan namespace. The file must define the `offsite` remote. This example assumes static files and leaves Nginx running.

### [Validation](advanced/validation/backup.yaml)

Check a directory of static sites before uploading. The root needs a nonempty homepage and at least one nonempty JPEG or PNG image matching the configured patterns. Every matching site index must be nonempty and have a sibling `assets` directory. A minimal valid tree looks like this.

```text
/srv/apps/nginx/sites/
├── index.html
├── images/
│   └── logo.png
└── blog/
    ├── index.html
    └── assets/
```

[The pre-backup hook](../reference/sources.md#reject-a-bad-source-early) checks the source. The backup includes the entire directory, even files outside these patterns.

### [Maintenance](advanced/maintenance/backup.yaml)

The basic source gets a separate repository and a retention policy of seven daily, four weekly and six monthly snapshots. On Sundays, prune starts at 06:00 UTC and a full data check starts at 07:00 UTC. Allow enough time between schedules for your repository size.

### [Deployment](advanced/deployment/backup.yaml)

Pause a single WordPress replica while copying its files to the worker's default staging volume. The Deployment must mount the specified host directory. The worker reads the rclone configuration from the node. Back up the WordPress database separately and coordinate the restore point with the files.

### [StatefulSet](advanced/statefulset/backup.yaml)

Use the `offsite` remote defined in the `rclone.conf` key of the `backup-rclone` Secret in the plan namespace. Stop a single PostgreSQL replica and stage the filesystem PVC in an `emptyDir` limited to 10 GiB. Check that scaling down retains the claim, shutdown is clean, and the volume root contains the complete data directory including `PG_VERSION`. External tablespaces require a different plan. Verify staging capacity and test recovery before applying the plan.
