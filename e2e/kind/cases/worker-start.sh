#!/usr/bin/env bash

controller=(-n kuberestic-system deployment/kuberestic-controller)
k set env "${controller[@]}" WORKER_START_TIMEOUT=20s
k rollout status "${controller[@]}" --timeout=120s
source e2e/kind/wait-for-admission.sh

# Leave this directory absent so the kubelet cannot mount the repository.
before=$(sample get pod writer-0 -o jsonpath='{.metadata.uid}')
sample patch --local -f e2e/kind/plan.yaml --type=merge -o yaml \
    -p "
metadata:
  name: blocked
spec:
  schedule: '* * * * *'
  repository:
    persistentVolumeClaim: null
    hostPath:
      path: /srv/backups/sample/blocked
      nodeName: $node
" |
    sample create -f -
uid=$(sample get bplan blocked -o jsonpath='{.metadata.uid}')
sample wait --for=jsonpath='{.status.phase}'=Failed bplan/blocked --timeout=150s
sample get bplan blocked -o jsonpath='{.status.message}' | grep -F 'Worker start timeout after 20s'
sample wait --for=delete job -l "kuberestic.io/plan-uid=$uid" --timeout=30s
[[ $(sample get pod writer-0 -o jsonpath='{.metadata.uid}') == "$before" ]]
[[ $(sample get sts writer -o jsonpath='{.spec.replicas}') == 1 ]]
sample delete bplan blocked
k set env "${controller[@]}" WORKER_START_TIMEOUT-
k rollout status "${controller[@]}" --timeout=120s
source e2e/kind/wait-for-admission.sh
