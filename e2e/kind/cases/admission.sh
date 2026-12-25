#!/usr/bin/env bash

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
