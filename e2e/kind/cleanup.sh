#!/usr/bin/env bash

cleanup() {
    trap - ERR
    local result=0
    if [[ $created == true ]]; then
        kind delete cluster --name "$name" || result=$?
    fi
    rm -rf -- "$tmp"
    return "$result"
}

diagnose() {
    k get pods -A -o wide || true
    k -n kuberestic-system logs deployment/kuberestic-controller --tail=20 || true
    sample logs job/manual --all-containers --tail=20 --pod-running-timeout=2s || true
    sample get backupplans -o yaml || true
    sample get events --sort-by=.metadata.creationTimestamp | tail -20 || true
}
