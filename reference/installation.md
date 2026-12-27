# Install the operator

This walkthrough uses a disposable Kubernetes cluster with one Linux amd64 node. It assumes you can run `kubectl` against that cluster and open a shell on the node. Examples use a POSIX shell. Run repository commands from the project root.

## 1. Check the environment

```sh
kubectl config current-context
kubectl get nodes -L kubernetes.io/hostname
```

Confirm you selected the intended cluster. Record the node name for hostPath scheduling. The project targets Kubernetes 1.37 and uses CronJob time zones.

Review [controller permissions](controller.md). Enable each plan namespace separately. Grant workload access only for the named Deployments and StatefulSets that the controller must stop and restart. Keep the controller at one replica.

## 2. Build the image

Use a Linux container builder with amd64 support. Replace the sample registry with one that your node can pull from. The push command publishes the image to that registry.

```sh
IMAGE=registry.example.org/team/kuberestic:0.1.0
podman build --platform linux/amd64 -f Containerfile -t "$IMAGE" .
podman run --rm "$IMAGE" crd
podman push "$IMAGE"
```

You can also load the image directly into your test node's container runtime. The image includes the controller, worker, Restic, rclone, and the tools for staging data.

## 3. Configure the Deployment

Edit `deploy/deployment.yaml` in your checkout.

| Setting                    | Value for this walkthrough            |
| -------------------------- | ------------------------------------- |
| `image` and `WORKER_IMAGE` | The same image reference as in step 2 |
| `LOCAL_REPOSITORY_ROOT`    | `/srv/backups`                        |

The Deployment uses a YAML anchor for both image references. A Kustomize image rewrite can leave the environment variable unchanged. Check both values in the rendered manifest. The local walkthrough requires neither rclone credentials nor a Telegram bot.

## 4. Install the controller

The Deployment enables automatic [webhook TLS](admission.md) with `--self-signed`. No certificate files or cert-manager installation are required. To use [your own certificate](admission.md#use-your-own-certificate), configure it before this step.

```sh
kubectl apply --server-side -k deploy/
kubectl wait --for=condition=Established crd/backupplans.kuberestic.io --timeout=60s
kubectl -n kuberestic-system rollout status deployment/kuberestic-controller
kubectl get bplan -A
```

An empty list of plans is expected on a new cluster. If the Deployment fails to start, check the image reference and Pod events with `kubectl -n kuberestic-system describe pods`.

Wait for the controller to become ready before creating plans. Allow a few seconds for Service routing to converge after a restart. The API server rejects new plans and spec changes while the webhook is unavailable.

The [next chapter](first-backup.md) creates a local repository and its password Secret. For an existing repository, use the original password and follow [repository setup](repositories.md).
