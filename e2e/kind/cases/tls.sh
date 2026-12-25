#!/usr/bin/env bash

ca() { k -n kuberestic-system get secret kuberestic-tls -o jsonpath='{.data.ca\.crt}'; }
bundle() { k get validatingwebhookconfiguration kuberestic-controller -o jsonpath='{.webhooks[0].clientConfig.caBundle}'; }
controller_uid() { k -n kuberestic-system get pods -l app=kuberestic-controller -o jsonpath='{.items[0].metadata.uid}'; }

sample create -f e2e/kind/plan.yaml
sample wait --for=jsonpath='{.status.phase}'=Ready bplan/archive --timeout=90s
plan_uid=$(sample get bplan archive -o jsonpath='{.metadata.uid}')
pod_uid=$(controller_uid)
old=$(ca)
[[ -n $old && $(bundle) == "$old" ]]

# Trigger a new CA without waiting for expiry. Keep exercising spec admission during rotation.
k -n kuberestic-system delete secret kuberestic-tls
overlap=false
deadline=$((SECONDS + 240))
while ((SECONDS < deadline)); do
    sample patch bplan archive --type=merge --dry-run=server -p '{"spec":{"schedule":"1 0 29 2 *"}}' >/dev/null
    trusted=$(bundle)
    if [[ $trusted != "$old" ]]; then
        new=$(ca)
        [[ -n $new && $new != "$old" ]]
        if [[ $trusted == "$new" ]]; then
            break
        fi
        [[ $(printf %s "$trusted" | base64 -d | grep -c 'BEGIN CERTIFICATE') == 2 ]]
        overlap=true
    fi
    sleep 5
done
[[ $overlap == true && $(bundle) == "$(ca)" ]]
[[ $(controller_uid) == "$pod_uid" ]]
sample patch bplan archive --type=merge -p '{"spec":{"schedule":"1 0 29 2 *"}}'
[[ $(sample get bplan archive -o jsonpath='{.metadata.uid}') == "$plan_uid" ]]
sample delete bplan archive --timeout=60s
echo "Webhook CA rotated in place"

# Hand the same valid key pair to external mode. The controller must leave it untouched.
operator() { k -n kuberestic-system "$@"; }
operator annotate secret kuberestic-tls kuberestic.io/self-signed-
version=$(operator get secret kuberestic-tls -o jsonpath='{.metadata.resourceVersion}')
operator patch deploy kuberestic-controller --type=json -p '[{"op":"remove","path":"/spec/template/spec/containers/0/args/1"}]'
operator rollout status deployment/kuberestic-controller --timeout=120s
# Service routing may lag behind the replacement Pod's readiness.
deadline=$((SECONDS + 30))
until sample create --dry-run=server -f e2e/kind/plan.yaml; do
    if ((SECONDS >= deadline)); then
        exit 1
    fi
    sleep 1
done
[[ $(operator get secret kuberestic-tls -o jsonpath='{.metadata.resourceVersion}') == "$version" ]]
echo "External TLS Secret preserved"
