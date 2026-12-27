#!/usr/bin/env bash

sample exec writer-0 -- sh -ec 'echo volume-proof > /data/proof'
before=$(sample get pod writer-0 -o jsonpath='{.metadata.uid}')
sample patch --local -f e2e/kind/plan.yaml --type=merge -o yaml \
    -p "
spec:
  repository:
    persistentVolumeClaim: null
    hostPath:
      path: /srv/backups/sample/archive
      nodeName: $node
    password:
      shared: null
      secretRef:
        name: custom-password
        key: password
" |
    sample create -f -
sample wait --for=jsonpath='{.status.phase}'=Ready bplan/archive --timeout=90s
uid=$(sample get bplan archive -o jsonpath='{.metadata.uid}')
cronjob="cronjob/kuberestic-${uid//-/}-backup"

# The shared password works. Neither a missing nor an incorrect override may fall back to it.
expect_rejection() {
    local job=$1 message=$2
    sample create job "$job" --from="$cronjob"
    sample wait --for=condition=Failed "job/$job" --timeout=120s
    sample logs "job/$job" -c validate | grep -F "$message"
    sample wait --for=jsonpath='{.status.phase}'=Failed bplan/archive --timeout=60s
    [[ $(sample get pod writer-0 -o jsonpath='{.metadata.uid}') == "$before" ]]
    [[ $(sample get sts writer -o jsonpath='{.spec.replicas}') == 1 ]]
}

expect_rejection missing-password 'cannot read configured Restic password'
sample create secret generic custom-password --from-literal=password=incorrect
expect_rejection wrong-password 'cannot open Restic repository'

# An explicit password must work without permission to read shared credentials.
k -n kuberestic-system delete rolebinding kuberestic-worker-sample
sample patch secret custom-password --type=merge -p '{"stringData":{"password":"test1234"}}'
sample create job custom-password --from="$cronjob"
sample wait --for=condition=Complete job/custom-password --timeout=180s
sample wait --for=jsonpath='{.status.phase}'=Succeeded bplan/archive --timeout=60s
sample delete bplan archive --timeout=60s
grant_defaults
echo "Credential overrides and preflight passed"
