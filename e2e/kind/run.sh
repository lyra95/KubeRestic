#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

case ${1:-all} in
    all) cases=(admission backup-restore credentials tls) ;;
    admission | backup-restore | credentials | tls) cases=("$1") ;;
    *)
        echo "Usage: $0 [all|admission|backup-restore]" >&2
        exit 2
        ;;
esac

source e2e/kind/cleanup.sh
source e2e/kind/setup.sh
for test_case in "${cases[@]}"; do
    echo "Running $test_case"
    case $test_case in
        admission) (source e2e/kind/cases/admission.sh) ;;
        credentials) (source e2e/kind/cases/credentials.sh) ;;
        tls) (source e2e/kind/cases/tls.sh) ;;
        backup-restore) (source e2e/kind/cases/backup-restore.sh) ;;
    esac
done
