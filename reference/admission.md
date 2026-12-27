# Validate plans at admission

The API server calls the HTTPS webhook when a plan is created or its spec changes. The controller uses the same validator during reconciliation and before backup. Create referenced PVCs and workloads first. In manual mode install `deploy/worker/rbac.yaml` in the plan namespace. For [managed workers](controller.md), admission dry-runs missing accounts and bindings. The webhook checks the password Secret reference. The worker verifies its contents before scale-down. Only reconciliation persists these resources. The webhook rejects terminating or lost claims and accepts pending claims that can bind on first use. The controller gets the named hostPath node and rejects missing or terminating nodes. A temporary NotReady condition does not invalidate a plan. An explicit workload Pod template `nodeName` must match the hostPath source node. Metadata-only updates, status changes and deletion stay outside the webhook so finalizers can make progress.

The webhook submits all generated CronJobs to the API server with server-side dry run. An invalid backup, prune or check schedule rejects the entire plan. Before applying a new generation, the controller repeats the dry run. A successful check cannot guarantee that later writes succeed.

Allow traffic from the API server to the Service on port 443 and the controller on port 8443. After a rollout, Service routing can lag behind Pod readiness. Test a new plan with `kubectl create --dry-run=server -f backup.yaml` in the plan namespace. If the connection is refused, retry after a few seconds. For persistent errors check the Service endpoints and controller logs.

## Default certificate management

The included Deployment runs `kuberestic controller --self-signed`. On first use it creates the `kuberestic-tls` Secret in the controller namespace, marked with `kuberestic.io/self-signed: "true"`. It stores the serving certificate, its private key and the public CA certificate. It discards the CA signing key. Keep this Secret across restarts and restrict access to it.

The controller reuses the certificate for up to 335 days. Within 30 days of expiry it generates a new one-year certificate and a new CA. It checks the Secret and reconciles the webhook CA bundle every minute. Let the controller manage `webhooks[].clientConfig.caBundle` if you use GitOps.

## Use your own certificate

Before installing, remove `--self-signed` from the Deployment arguments. Create the namespace and provide a Secret with three PEM files. Include the DNS name `kuberestic-controller.kuberestic-system.svc` in the server certificate's subject alternative names. Adjust the namespace component if needed. Place any intermediates after the leaf in `tls.crt`.

```sh
kubectl apply -f deploy/namespace.yaml
kubectl -n kuberestic-system create secret generic kuberestic-tls \
  --type=kubernetes.io/tls \
  --from-file=/secure/path/tls.crt \
  --from-file=/secure/path/tls.key \
  --from-file=/secure/path/ca.crt \
  --dry-run=client -o yaml | kubectl apply --server-side -f -
```

Repeat the Secret update before expiry. Keep all three files consistent in one update. The controller checks the certificate chain, DNS name and key before reloading. At startup, the controller must load a valid certificate and publish trust before processing plans. Startup failures exit the process so Kubernetes can retry. A failed refresh leaves the previous configuration in memory and logs an error. The controller refuses to take ownership of an external Secret. Switching modes requires replacing the Secret and restarting the controller during a maintenance window.

## What happens during rotation

The controller can reload a certificate under the same CA without restarting. When the CA changes, it publishes both CAs, waits for the next check, switches the live certificate, then removes the old CA on the following check. This overlap allows time for API servers to observe the new trust bundle. Avoid restarting the single controller during rotation. Startup uses the current Secret directly.

Existing plans and Restic snapshots do not depend on the webhook certificate. A slow API server cache, an expired certificate or a controller restart can briefly block new plans and spec updates. Retry those requests after the webhook recovers. The webhook fails closed to preserve checks such as rejecting a StatefulSet that deletes claims on scale-down.
