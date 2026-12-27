# Build and test locally

The controller and worker share the `kuberestic-operator` binary. The `kuberestic` CLI generates CRD and RBAC manifests offline. The repository uses Rust 2024, with the minimum version declared in `Cargo.toml`. rustup reads [rust-toolchain.toml](../rust-toolchain.toml) to select stable Rust with rustfmt and Clippy. If your installed stable compiler is too old, run `rustup update stable`. On Windows with the MSVC toolchain, install the Visual Studio C++ Build Tools with CMake support and the Windows SDK.

## Windows setup

Start in a regular PowerShell session on x64 Windows with Git and GNU Make on PATH. If the Visual C++ x64 runtime is missing, install it first so the WinGet configuration processor can start.

```powershell
winget install --id Microsoft.VCRedist.2015+.x64 --exact --source winget --scope machine
```

Review [the WinGet configuration](../configuration.winget.yaml) and run it from the repository root. Allow elevation when Visual Studio Installer or a package installer requests it. The developer tools run in your user account.

```powershell
winget configure validate -f .\configuration.winget.yaml
winget configure -f .\configuration.winget.yaml
```

Open a new PowerShell session so the updated PATH takes effect. From the repository root, verify that the active toolchain is `stable-x86_64-pc-windows-msvc` before running setup and the native tests.

```powershell
winget configure test -f .\configuration.winget.yaml
rustup show active-toolchain
make setup
make check
make test-rust
```

The configuration installs the Podman CLI, kind and kubectl on Windows. It does not create a VM or cluster. Run `make test-envtest` and `make test-kind` in Linux with the dependencies described below. Windows executables alone do not provide that environment.

## Linux setup with Nix

On x86-64 Linux, install Nix with the `nix-command` and `flakes` features enabled. From the repository root, enter the [development shell](../flake.nix).

```sh
nix develop
make check
make audit
make book
```

The shell provides the build dependencies, treefmt, Cargo tools and test clients. Skip `make setup` inside the shell. Rustup uses the repository's stable toolchain. Cargo, rustup, Go, npm and the integration tests may download additional files.

For the full suite, start Docker on the host and make sure your user can run `docker info`. The shell provides the CLI. Run `make test` inside the shell or `nix develop -c make test` from the checkout. The kind tests create and remove a disposable cluster.

The flake follows `nixpkgs-unstable`. To refresh the package set for both local development and CI, run `nix flake update nixpkgs`, test the shell and commit the updated `flake.lock`.

## Workspace

The root `Cargo.toml` defines dependency versions, package metadata, profiles, and lints. All five packages share one lockfile.

- [`kuberestic-api`](../crates/api) defines the CRD, shared names and offline plan validation.
- [`kuberestic-cli`](../crates/cli) builds the [`kuberestic` generator](../reference/cli.md). It uses the API without the operator runtime.
- [`kuberestic-operator`](../crates/operator) contains the controller and worker. The container builds only this package. `make build` builds both binaries.
- [`kuberestic-model`](../crates/model) runs the explorer and contains the controller scenarios and API server integration tests. It enables the operator's `fixtures` feature for `BackupPlan` and controller settings. Stateright is a dependency of this package only.
- [`kuberestic-test-support`](../crates/test-support) provides workspace paths, manifest loaders and Kubernetes fixtures. It is independent of the operator. The default operator build excludes it.

Use the [validation guide](coding-style/validation.md) to decide when to reject a configuration and which checks to repeat at run time.

## Test layout

- Put tests that need internal APIs in the [operator test modules](../crates/operator/src/tests/) by feature. Keep tests of private helpers beside their implementation.
- Use [Cargo integration tests](../crates/operator/tests/) for the public API, installation manifests, and shipped examples.
- Group [simulated cluster scenarios](../crates/model/src/tests/) by behavior. The [envtest target](../crates/model/tests/envtest/) separates API server rules from schedule reconciliation.

Keep data used by a single test or suite beside that test. Move a fixture into [test-support](../crates/test-support/) when independent suites reuse it. Change scenario-specific fields in the test that needs them.

| Module                   | Source                                                                                          |
| ------------------------ | ----------------------------------------------------------------------------------------------- |
| `test_support::deploy`   | Installation manifests in [deploy/](../deploy/)                                                 |
| `test_support::examples` | Published plans in [examples/](../examples/)                                                    |
| `test_support::fixtures` | Shared synthetic resources in [crates/test-support/fixtures/](../crates/test-support/fixtures/) |

Centralize paths in [paths.rs](../crates/test-support/src/paths.rs). Keep fixtures that depend on operator types in [the operator](../crates/operator/src/fixtures.rs).

## Format the repository

Outside the Nix shell, install rustfmt, Go, Git, GNU Make and Node.js with npx on PATH. Run `make setup` to install the development tools. If treefmt is missing from PATH, the target builds it from a temporary checkout of the default branch to work around [treefmt issue #716](https://github.com/numtide/treefmt/issues/716). Ensure the Go binary directory (`GOBIN`, or `GOPATH/bin` by default) is on PATH. Treefmt runs Prettier and Taplo through `npx` and shfmt through `go run`. These commands request the latest releases and may need network access even when cached. Run `make fmt` from the repository root to format files. Use `treefmt --no-cache` after changing formatter settings.

Keep file routing in `treefmt.toml`. Configure Rust in `rustfmt.toml`, Markdown and YAML in
`.prettierrc.yaml`, TOML in `taplo.toml`, and shell scripts in `.editorconfig`. Prettier skips generated YAML and local files
listed in `.prettierignore`.

## Check a change

Outside the Nix shell, install GNU Make and run `make setup` to install cargo-shear, cargo-deny, and typos with Cargo. Run `make check` for formatting, linting, and `test-fast`. Run `make audit` separately to check dependency advisories, licenses, bans, and sources.

Run `make lint-shell` for ShellCheck alone. The Makefile runs the latest npm wrapper through `npx`. The wrapper downloads the latest ShellCheck binary from GitHub on first use. ShellCheck follows the scripts sourced by `e2e/kind/run.sh` so setup, cleanup and all test cases share the same shell context. Add new standalone entry points to `lint-shell`.

Run **`make test`** for the full suite. It runs `test-rust`, `test-envtest`, and `test-kind` in order. Install Restic and kubeconform on PATH. Kubeconform may download Kubernetes 1.37 schemas. See [Test on kind](#test-on-kind) for the container and cluster tools.

Choose a narrower target for local development.

| Target                  | Coverage                                                                        |
| ----------------------- | ------------------------------------------------------------------------------- |
| `make test-fast`        | Default tests across the workspace. No cluster or external binaries required.   |
| `make test-rust`        | Default features plus the Restic round trip and CronJob schema validation       |
| `make test-operator`    | Default operator tests                                                          |
| `make test-restic`      | Backup, retention, pruning, verification, and restore in a temporary repository |
| `make test-kubeconform` | Validate generated CronJobs against Kubernetes 1.37 schemas                     |
| `make test-mock`        | Controller and admission scenarios with `kube-fake-client`                      |
| `make test-model`       | Stateright recovery model only                                                  |
| `make test-envtest`     | BackupPlan lifecycle against an isolated Kubernetes API server and etcd         |
| `make test-kind`        | All end-to-end cases on one disposable cluster                                  |

## Test against the API server

Run `make test-envtest` on Linux with Go, C and C++ compilers, CMake, and libclang installed. The optional [Rust envtest wrapper](https://github.com/kube-rs/envtest) builds a Go bridge. Allow network access on the first run for Go modules, toolchain downloads, and Kubernetes 1.37.0 test binaries. The default Rust tests and operator build skip this dependency.

Each [API server test](../crates/model/tests/envtest/) starts its own API server and etcd through a [shared fixture](../crates/model/tests/envtest/fixture.rs). The tests cover CRD validation, stale writes, status updates, CronJob changes, and finalizer cleanup. Use kind for webhook routing and workloads that need running pods.

## Explore recovery scenarios

See the [model checking style guide](coding-style/model-checking.md) when adding events or properties.

Run `make test-model` to search the [Stateright model](../crates/model/src/recovery.rs) breadth-first. The same check runs in `make test`.

Run `make serve-model` to start the [model explorer](../crates/model/src/main.rs) with `cargo run --locked -p kuberestic-model`. Open <http://127.0.0.1:3001> to step through events. Stop the explorer with Ctrl+C.

The model starts after validation for one staged Deployment backup. Each reconciliation uses the production controller and a fresh `kube-fake-client` seeded from the current state. Events can replace the worker, expire the deadline, delete the plan, finish the copy, or report workload readiness. After scale-down, one matching Pod remains until a single `WorkloadPodGone` event removes it. The model assumes eventual Pod removal and checks that the controller never requests a replacement while that Pod remains. One crash can occur between a successful scale patch and the plan status write.

```mermaid
sequenceDiagram
    participant C as Controller
    participant K as Kubernetes API
    participant W as Worker
    C->>K: Set replicas to zero and record ownership
    C->>K: Allow copy after pods exit
    W->>K: Report copy failure
    C->>K: Restore replicas and clear ownership
    Note over C: Crash before saving plan status
    K->>K: Mark plan for deletion
    C->>K: Read persisted state after restart
    C->>K: Fail the run and release the finalizer
```

Upload requires a successful copy, the original worker, and a ready workload. Failure and finalization require the replica count and ownership marker to be restored. The model skips unchanged states and ends at upload permission, failure, or finalizer removal. It checks progress on terminating paths. It assumes the API remains available and excludes concurrent plans, indefinite outages, and arbitrary interleavings inside one reconciliation.

## Test on kind

Run `make test-kind` from a Linux shell with Bash, Docker, kind v0.33.0, and kubectl v1.37.0 on PATH. Set `KIND_EXPERIMENTAL_PROVIDER=podman` to use Podman. This suite runs separately from `make check`.

The runner builds the operator image and creates a single-node Kubernetes 1.37.0 cluster with its own temporary kubeconfig. It uses the default self-signed webhook configuration and removes the cluster and temporary files on exit. The test volumes live inside the kind node. To skip the build, set `KIND_IMAGE_ARCHIVE` to an image archive saved with the tag `localhost/kuberestic:kind-e2e`.

Run each case individually from the repository root. Each invocation includes setup and cleanup.

- `make test-kind-admission` checks that the API server rejects a plan when scaling down would delete StatefulSet claims.
- `make test-kind-backup-restore` runs a backup from the generated CronJob, checks that the writer restarts, restores the file with Restic, and verifies CronJob cleanup.
- `make test-kind-credentials` verifies that a missing or invalid password leaves the writer running and a corrected Secret allows the next run.
- `make test-kind-worker-start` verifies cleanup of a scheduled Job blocked by a missing host directory while the writer stays online.
- `make test-kind-tls` forces a CA change and checks admission and plan identity across rotation. It then verifies that external mode preserves the supplied Secret.

## Change generated RBAC

Change the generator in `crates/cli/src/rbac.rs`. Run `make rbac` and review the generated namespace manifest, scale-down examples and kind fixture before committing. Keep application grants out of the controller installation. Both `make test-fast` and `make test-rust` run `make rbac-check` without changing the files.

## Change the API

Define the schema and printer columns in `crates/api/src/lib.rs`. The CLI and schema tests both use `BackupPlan::crd()`. Run `make crd-check` to compare CLI output with the checked-in YAML without modifying it. This test also runs in `make check`. Regenerate the CRD after intentional changes. Render the installation with `kubectl kustomize deploy/`. Review the diff and update the [field reference](../reference/backupplan.md) and affected examples.

```sh
make crd
git diff -- deploy/backupplans.generated.yaml

for plan in examples/basic examples/advanced/*; do
  kubectl kustomize "$plan"
done
```

## Find the implementation

Paths below are relative to [the operator source](../crates/operator/src).

| Path                     | Responsibility                                                 |
| ------------------------ | -------------------------------------------------------------- |
| `settings.rs`            | Operator settings and policy checks                            |
| `controller/mod.rs`      | Plan reconciliation, worker selection, status, and cleanup     |
| `controller/jobs.rs`     | CronJob templates                                              |
| `controller/recovery.rs` | Conditional workload changes, ownership, and recovery          |
| `source/mod.rs`          | Volume resolution and checks shared by admission and execution |
| `source/workload.rs`     | Deployment and StatefulSet access                              |
| `webhook.rs`             | HTTPS admission endpoint                                       |
| `worker/mod.rs`          | Run authorization, staging, and step execution                 |
| `source/validation.rs`   | Empty source and file size checks                              |
| `worker/restic.rs`       | Restic command arguments and process execution                 |
| `alert/mod.rs`           | Alert events, message formatting, and delivery routing         |
| `alert/telegram.rs`      | Telegram configuration, credentials, and HTTP delivery         |

The controller decides when to emit an event. The alert module routes it to the configured destinations. Telegram is the only delivery implementation today.

## Preview the reference

Install [mdBook](https://rust-lang.github.io/mdBook/guide/installation.html) and run `make serve` from the repository root. Open <http://localhost:3000> to preview changes as you edit. Press Ctrl+C to stop the server.

Add public chapters to [the table of contents](../reference/SUMMARY.md). Keep development notes in `docs/`. Run `make book` to build the static site in `target/book/`.
