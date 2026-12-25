#!/usr/bin/env bash

# Service routing may lag behind the replacement Pod's readiness.
admission_deadline=$((SECONDS + 30))
until sample create --dry-run=server -f e2e/kind/plan.yaml; do
    if ((SECONDS >= admission_deadline)); then
        exit 1
    fi
    sleep 1
done
