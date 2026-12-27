.PHONY: check setup build crd crd-check rbac rbac-check fmt fmt-check lint lint-shell audit serve-model book serve
.PHONY: test test-rust test-fast test-operator test-restic test-kubeconform test-mock test-model test-envtest
.PHONY: test-kind test-kind-admission test-kind-backup-restore test-kind-credentials test-kind-worker-start test-kind-tls

BASH ?= bash

check: fmt-check lint test-fast

.PHONY: setup-treefmt
setup: setup-treefmt
	cargo install --locked cargo-shear cargo-deny typos-cli

# Switch to go run once a release includes numtide/treefmt#756.
setup-treefmt:
	node scripts/install-treefmt.mjs

build:
	cargo build --locked -p kuberestic-operator -p kuberestic-cli

crd:
	$(generate) crd -o deploy/backupplans.generated.yaml

crd-check:
	cargo test --locked -p kuberestic-cli --test crd

generate = cargo run --locked -p kuberestic-cli -- generate
rbac-check: check_rbac = --check
rbac rbac-check:
	$(generate) namespace-rbac -o deploy/namespace-rbac.generated.yaml $(check_rbac)
	$(generate) plan-rbac -f examples/advanced/deployment/backup.yaml -o examples/advanced/deployment/backup-rbac.generated.yaml $(check_rbac)
	$(generate) plan-rbac -f examples/advanced/statefulset/backup.yaml -o examples/advanced/statefulset/backup-rbac.generated.yaml $(check_rbac)
	$(generate) plan-rbac -f e2e/kind/plan.yaml -o e2e/kind/backup-rbac.generated.yaml $(check_rbac)

fmt:
	treefmt

fmt-check:
	cargo fmt --all --check
	treefmt --ci

lint: lint-shell
	cargo clippy --workspace --locked --all-targets -- -D warnings
	cargo shear
	typos

lint-shell:
	npx --yes shellcheck@latest --external-sources --check-sourced e2e/kind/run.sh

audit:
	cargo deny --locked check

test: test-rust test-envtest test-kind

test-rust: rbac-check
	cargo test --locked --workspace -- --include-ignored

test-fast: rbac-check
	cargo test --locked --workspace

test-operator:
	cargo test --locked -p kuberestic-operator

test-restic:
	cargo test --locked -p kuberestic-operator --lib tests::restic::real_restic_round_trip -- --exact --ignored

test-kubeconform:
	cargo test --locked -p kuberestic-operator --lib tests::cronjobs::cronjob_schemas -- --exact --ignored

test-mock:
	cargo test --locked -p kuberestic-model tests::

test-model:
	cargo test --locked -p kuberestic-model recovery::recovery_interleavings -- --exact --nocapture

test-envtest:
	cargo test --locked -p kuberestic-model --features envtest --test envtest

test-kind:
	$(BASH) e2e/kind/run.sh

test-kind-admission test-kind-backup-restore test-kind-credentials test-kind-worker-start test-kind-tls:
	$(BASH) e2e/kind/run.sh $(@:test-kind-%=%)

serve-model:
	cargo run --locked -p kuberestic-model

book:
	mdbook build

serve:
	mdbook serve --hostname 127.0.0.1 --port 3000
