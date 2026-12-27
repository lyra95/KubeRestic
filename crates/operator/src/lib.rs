mod access;
mod alert;
use kuberestic_api as api;
mod controller;
#[cfg(any(test, feature = "fixtures"))]
#[expect(
    clippy::unwrap_used,
    reason = "Malformed test fixtures must fail immediately"
)]
pub mod fixtures;
mod settings;
mod source;
#[cfg(test)]
mod tests;
mod tls;
mod webhook;
mod worker;

pub use api::BackupPlan;
pub use controller::recovery::MARKER;
pub use controller::{ContextData, start};
pub use settings::Settings;
pub use webhook::router as admission_router;
pub use worker::run as run_worker;
