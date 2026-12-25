#!/usr/bin/env bash

# Source through run.sh so even a partial installation has an exit trap.
declare -F cleanup >/dev/null || {
    echo "Use e2e/kind/run.sh" >&2
    exit 2
}

export KIND_EXPERIMENTAL_PROVIDER=${KIND_EXPERIMENTAL_PROVIDER:-docker}
runtime=$KIND_EXPERIMENTAL_PROVIDER
image=localhost/kuberestic:kind-e2e
# Kubernetes 1.37.0 from kind v0.33.0.
node_image=docker.io/kindest/node@sha256:a1ed56cfb0e7b93589bdf97c8cd566405a265939e3620fc4f5de89adff580ae5
for tool in "$runtime" kubectl kind; do
    command -v "$tool" >/dev/null || {
        echo "Missing tool: $tool" >&2
        exit 1
    }
done
tmp=$(mktemp -d /tmp/kuberestic-kind.XXXXXXXXXX)
name=kuberestic-${tmp##*.}
name=$(echo "$name" | tr '[:upper:]' '[:lower:]')
export KUBECONFIG=$tmp/config
created=false
trap cleanup EXIT
if [[ -z ${KIND_IMAGE_ARCHIVE:-} ]]; then
    "$runtime" build -f Containerfile -t "$image" .
    "$runtime" save -o "$tmp/operator.tar" "$image"
    KIND_IMAGE_ARCHIVE=$tmp/operator.tar
fi
kind create cluster --name "$name" --image "$node_image" --wait 120s
created=true
kind load image-archive "$KIND_IMAGE_ARCHIVE" --name "$name"

[[ $(kubectl config current-context) == "kind-$name" ]]
node=$name-control-plane
if [[ $runtime == podman ]] && ! kubectl --request-timeout=5s get --raw=/readyz >/dev/null; then
    # Some Podman VMs do not forward the loopback port.
    ip=$(podman inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$node")
    kubectl config set-cluster "kind-$name" --server="https://$ip:6443"
fi
k() { kubectl --context "kind-$name" "$@"; }
sample() { k -n sample "$@"; }
trap diagnose ERR

"$runtime" exec "$node" mkdir -p /srv/apps/sample /srv/backups/sample/archive
k kustomize deploy/ |
    sed "s|localhost/kuberestic:0.1.0|$image|g" |
    k apply --server-side -f -
k wait --for=condition=Established crd/backupplans.kuberestic.io --timeout=60s
k -n kuberestic-system rollout status deployment/kuberestic-controller --timeout=120s
k create namespace sample
sample apply -f deploy/worker/rbac.yaml
grant_defaults() {
    k -n kuberestic-system create rolebinding kuberestic-worker-sample \
        --role=kuberestic-credentials --serviceaccount=sample:kuberestic-worker
}
grant_defaults
k -n kuberestic-system create secret generic kuberestic-credentials --from-literal=restic-password=test1234
sample apply -f e2e/kind/fixtures.yaml
sample wait --for=condition=Ready pod/verifier --timeout=120s
sample rollout status statefulset/writer --timeout=120s
sample exec verifier -- restic -r /repos/archive init
