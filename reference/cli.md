# Generate RBAC with the CLI

The optional `kuberestic` CLI renders YAML locally. It does not contact Kubernetes, read kubeconfig, apply permissions or change Git. You can also write the [required permissions](controller.md#access-granted-by-the-manifests) by hand.

Install the CLI from a checkout matching your operator version. Run this from the repository root with the project's Rust toolchain.

```sh
cargo install --locked --path crates/cli
kuberestic generate --help
```

## Once per namespace

Generate a worker ServiceAccount and two RoleBindings for an existing namespace. The [operator installation](installation.md) supplies the referenced ClusterRoles.

```sh
kuberestic generate namespace-rbac -n demo -o namespace-rbac.generated.yaml
```

The worker can read plans in `demo`. The controller can manage schedules there. This command creates no Namespace, password Secret or workload grant.

## Once per plan that stops a workload

Run this from the directory containing a single `BackupPlan` manifest.

```sh
kuberestic generate plan-rbac -f backup.yaml -n demo -o backup-rbac.generated.yaml
```

For a plan named `nightly` that stops Deployment `website`, the Role and RoleBinding are named `kuberestic-quiesce-nightly`. The Role grants `get` and `patch` on Deployment `website` alone. A StatefulSet target uses the same verbs on the named StatefulSet. Use a separate output file per plan. Two plans can target the same workload without sharing a Role.

When `strategy.quiesce` is absent, the command succeeds with empty stdout and an explanation on stderr. With `-o`, it writes an empty file so that old grants disappear from the generated output. Omit empty files from your deployment. Regenerating a file does not revoke live permissions. Wait for active backups and recovery to finish before removing obsolete Roles and RoleBindings through your deployment process.

## Select namespaces

- `-n` or `--namespace` sets the target namespace. For plan RBAC, the CLI also accepts `metadata.namespace`. If both are present they must match.
- Omit both to leave the target namespace unset. Supply it with `kubectl -n demo` when applying the YAML or set it in a Kustomization.
- Both commands accept `--controller-namespace`, which defaults to `kuberestic-system`. The controller ServiceAccount subject always includes this namespace.

The CLI validates the plan structure and static rules. Admission checks cluster resources and runs server-side dry runs. Workers verify credentials and repository access before scale-down.

## Review and commit

Without `-o` or `--output`, the CLI writes YAML to stdout. Prefer `-o` when updating tracked files. Shell redirection can truncate an existing file before validation starts. The CLI refuses to replace nonempty files without its generated header.

Review the generated permissions alongside the plan. Keep RBAC changes under administrator review. Deploy the namespace and workload grants before the plan. Check for drift in CI with the same commands and `--check`.

```sh
kuberestic generate namespace-rbac -n demo -o namespace-rbac.generated.yaml --check
kuberestic generate plan-rbac -n demo -f backup.yaml -o backup-rbac.generated.yaml --check
```

The check requires an output path. It exits unsuccessfully if the file is missing or differs and never writes to it. The same output options work with `kuberestic generate crd`.

## Optional Kustomize reuse

To share namespace grants, generate `rbac.generated.yaml` once in a directory such as `backup-access` with `kuberestic generate namespace-rbac -o rbac.generated.yaml`. Add a `kustomization.yaml` there.

```yaml
apiVersion: kustomize.config.k8s.io/v1beta1
kind: Kustomization
resources:
  - rbac.generated.yaml
```

In a sibling application directory, omit `metadata.namespace` from the plan and run `kuberestic generate plan-rbac -f backup.yaml -o backup-rbac.generated.yaml`. A Kustomization for an application that uses scale-down can include the following resources.

```yaml
apiVersion: kustomize.config.k8s.io/v1beta1
kind: Kustomization
namespace: demo
resources:
  - ../backup-access
  - backup-rbac.generated.yaml
  - backup.yaml
```

Render with `kubectl kustomize .` and review the namespaces, subjects and workload names. The CLI reads the input file directly. If overlays change the workload target or plan name, generate from the final plan instead.
