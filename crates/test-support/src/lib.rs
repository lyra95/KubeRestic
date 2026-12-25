//! Shared test data, grouped by where it comes from.

/// Manifests shipped in the repository's deploy directory.
pub mod deploy;
/// User-facing backup plans and their Kustomizations.
pub mod examples;
/// Synthetic resources shared by multiple test suites.
pub mod fixtures;
pub mod paths;
mod yaml;
