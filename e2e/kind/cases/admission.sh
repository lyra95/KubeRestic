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

sample patch --local -f e2e/kind/plan.yaml --type=merge -o yaml \
    -p '{"spec":{"check":{"schedule":"99 0 * * *"}}}' >"$tmp/invalid-cron.yaml"
if sample create --dry-run=server -f "$tmp/invalid-cron.yaml" 2>"$tmp/denial"; then
    echo "Webhook accepted invalid check schedule" >&2
    exit 1
fi
grep -q 'check dry run failed' "$tmp/denial"
[[ -z $(sample get cronjobs -o name) ]]
echo "Invalid check schedule rejected before creating any CronJob"
