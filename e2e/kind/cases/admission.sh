#!/usr/bin/env bash

identity=system:serviceaccount:kuberestic-system:kuberestic-controller
sample auth can-i patch statefulsets.apps/writer --as="$identity" --quiet
sample auth can-i create cronjobs.batch --as="$identity" --quiet
for denied in "sample patch statefulsets.apps/other" "sample patch deployments.apps/writer" "default patch statefulsets.apps/writer" "default create cronjobs.batch"; do
    read -r ns verb resource <<<"$denied"
    [[ $(k -n "$ns" auth can-i "$verb" "$resource" --as="$identity") == no ]]
done

# Require the specific admission denial, not just a failed API call.
sample patch sts writer --type=merge -p '{"spec":{"persistentVolumeClaimRetentionPolicy":{"whenScaled":"Delete"}}}'
if sample create --dry-run=server -f e2e/kind/plan.yaml 2>"$tmp/denial"; then
    echo "Webhook accepted unsafe scale-down" >&2
    exit 1
fi
cat "$tmp/denial"
grep -q 'whenScaled: Delete' "$tmp/denial"
sample patch sts writer --type=merge -p '{"spec":{"persistentVolumeClaimRetentionPolicy":{"whenScaled":"Retain"}}}'
sample rollout status sts/writer --timeout=90s
echo "Unsafe scale-down rejected"

expect_denial() {
    local patch=$1 reason=$2
    sample patch --local -f e2e/kind/plan.yaml --type=merge -o yaml -p "$patch" >"$tmp/invalid.yaml"
    if sample create --dry-run=server -f "$tmp/invalid.yaml" 2>"$tmp/denial"; then
        echo "Webhook accepted invalid plan, expected $reason" >&2
        exit 1
    fi
    grep -F "$reason" "$tmp/denial"
}

expect_denial '{"spec":{"jobTimeoutSeconds":0}}' 'spec.jobTimeoutSeconds'
expect_denial '{"spec":{"jobTimeoutSeconds":4294967296}}' 'spec.jobTimeoutSeconds'
expect_denial '{"spec":{"check":{"schedule":"99 0 * * *"}}}' 'check dry run failed'
expect_denial '{"spec":{"hooks":{"preBackup":{"command":[]}}}}' 'missing preBackup command'
expect_denial '{"spec":{"strategy":{"staging":{"volume":{"emptyDir":{"sizeLimit":"0"}}}}}}' 'sizeLimit must be positive'
sample delete serviceaccount kuberestic-worker
expect_denial '{}' 'missing ServiceAccount sample/kuberestic-worker'
sample apply -f deploy/namespace-rbac.generated.yaml
sample delete rolebinding kuberestic-worker
expect_denial '{}' 'cannot get backupplans sample/archive'
sample apply -f deploy/namespace-rbac.generated.yaml
expect_denial '{"spec":{"repository":{"passwordSecretRef":null}}}' 'spec.repository.passwordSecretRef'
[[ -z $(sample get cronjobs -o name) ]]
echo "Invalid plans rejected before creating any CronJob"
