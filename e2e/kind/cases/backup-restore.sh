#!/usr/bin/env bash

sample exec verifier -- restic -r /repos/archive init
sample exec writer-0 -- sh -ec 'echo volume-proof > /data/proof'

sample create -f e2e/kind/plan.yaml
sample wait --for=jsonpath='{.status.phase}'=Ready bplan/archive --timeout=90s
uid=$(sample get bplan archive -o jsonpath='{.metadata.uid}')
before=$(sample get pod writer-0 -o jsonpath='{.metadata.uid}')
sample create job manual --from="cronjob/kuberestic-${uid//-/}-backup"
sample wait --for=jsonpath='{.status.conditions}' job/manual --timeout=180s
sample wait --for=condition=Complete job/manual --timeout=15s
sample wait --for=jsonpath='{.status.phase}'=Succeeded bplan/archive --timeout=60s
sample wait --for=condition=Ready pod/writer-0 --timeout=60s
[[ $(sample get pod writer-0 -o jsonpath='{.metadata.uid}') != "$before" ]]
sample exec verifier -- restic -r /repos/archive restore latest --verify --target /restored
[[ $(sample exec verifier -- cat /restored/snapshots/archive/proof) == volume-proof ]]
sample delete bplan archive --timeout=60s
[[ -z $(sample get cronjobs -o name) ]]
echo "kind backup and restore passed"
