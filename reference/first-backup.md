# Run your first backup

Back up one text file without stopping its reader. Use a fresh test cluster with the [operator installed](installation.md) and no existing `demo` namespace or `backup-credentials` Secret. The example uses the default repository root.

## 1. Prepare the node

On the worker node, use an administrative shell with Restic and OpenSSL available. The following commands create a new password and repository. Stop if any of the example paths already contain data.

```sh
set -eu
umask 077
export RESTIC_REPOSITORY=/srv/backups/demo/archive
export RESTIC_PASSWORD_FILE=/root/restic-demo.password
test ! -e "$RESTIC_REPOSITORY"
test ! -e "$RESTIC_PASSWORD_FILE"
test ! -e /srv/apps/demo
mkdir -p /srv/apps/demo/data "$RESTIC_REPOSITORY"
printf '%s\n' 'first backup' > /srv/apps/demo/data/note.txt
openssl rand -hex 32 > "$RESTIC_PASSWORD_FILE"
restic init
```

Keep the password in a secure location outside the cluster. Run the next command from a trusted shell with access to the password file and the correct kubeconfig. Adjust the local file path if you use a different machine.

```sh
kubectl create namespace demo
kubectl -n demo apply -f deploy/worker/rbac.yaml
kubectl -n demo create secret generic backup-credentials \
  --from-file=restic-password=/root/restic-demo.password
```

## 2. Start a reader

In `deployment.yaml`, replace `worker-1` with the hostname label of the node you prepared.

```yaml
apiVersion: apps/v1
kind: Deployment
metadata:
  name: archive
  namespace: demo
spec:
  selector:
    matchLabels:
      app: archive
  template:
    metadata:
      labels:
        app: archive
    spec:
      nodeSelector:
        kubernetes.io/hostname: worker-1
      containers:
        - name: reader
          image: busybox:1.38.0
          command: ["sh", "-c", "cat /data/note.txt && sleep 86400"]
          volumeMounts:
            - name: data
              mountPath: /data
              readOnly: true
      volumes:
        - name: data
          hostPath:
            path: /srv/apps/demo/data
            type: Directory
```

```sh
kubectl apply -f deployment.yaml
kubectl -n demo rollout status deployment/archive
kubectl -n demo logs deployment/archive
```

The reader should print `first backup`. Resolve any mount or scheduling error before proceeding.

## 3. Add a suspended plan

Save this as `backup.yaml`. Replace `worker-1` with the Kubernetes node name for the same machine. The repository path ends in the namespace and plan name.

```yaml
apiVersion: kuberestic.io/v1alpha1
kind: BackupPlan
metadata:
  name: archive
  namespace: demo
spec:
  suspend: true
  schedule: "0 3 * * *"
  timeZone: Etc/UTC
  source:
    hostPath:
      path: /srv/apps/demo/data
      nodeName: worker-1
  validation:
    nonEmptyFiles:
      - note.txt
  repository:
    uri: /srv/backups/demo/archive
    passwordSecretRef:
      name: backup-credentials
      key: restic-password
```

```sh
kubectl apply -f backup.yaml
kubectl -n demo wait --for=jsonpath='{.status.phase}'=Suspended bplan/archive --timeout=90s
kubectl -n demo get cronjobs
```

Expect one suspended CronJob. If you see `Invalid`, read `kubectl -n demo get bplan archive -o yaml` and check `status.message`.

## 4. Run one backup

Set `suspend: false` in `backup.yaml`. This enables scheduled and manual runs. Avoid starting a manual Job close to the scheduled time.

```sh
kubectl apply -f backup.yaml
kubectl -n demo wait --for=jsonpath='{.status.phase}'=Ready bplan/archive --timeout=90s
plan_uid=$(kubectl -n demo get bplan archive -o jsonpath='{.metadata.uid}')
job="archive-manual-$(date +%s)"
cronjob=$(kubectl -n demo get cronjobs -l "kuberestic.io/plan-uid=$plan_uid,kuberestic.io/operation=backup" -o name)
kubectl -n demo create job "$job" --from="$cronjob"
kubectl -n demo wait --for=condition=Complete "job/$job" --timeout=5m
kubectl -n demo logs "job/$job" -c backup
kubectl -n demo get bplan archive
```

Look for a snapshot ID in the logs and a populated `lastBackupTime` once the controller observes completion. A wait timeout only ends the local wait. Inspect the [worker logs](troubleshooting.md) before retrying.

Continue to [verify a restore](restore.md) while the original file is still available.
