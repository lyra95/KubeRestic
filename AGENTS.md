# KubeRestic

KubeRestic is a simple, opinionated Kubernetes operator for scheduled Restic backups of filesystem volumes. Each namespaced `BackupPlan` selects one volume. The controller creates backup and maintenance CronJobs in the plan's namespace.

> **Active development.** We do not preserve backward compatibility at this stage. Expect breaking changes between releases.

## Repository guidelines

- Follow the [general coding style](docs/coding-style/general.md) for all changes. For Kubernetes manifests, also follow the [Kubernetes coding style](docs/coding-style/k8s.md).
- Follow the [model checking style](docs/coding-style/model-checking.md) when changing recovery logic or its model.
- Write public documentation, examples, and code comments in English. Keep the [guide contents](reference/SUMMARY.md) in sync with the chapters.
- Keep real credentials outside the repository.
