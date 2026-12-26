mod telegram;

use crate::api::{BackupPlan, Operation};
use kube::ResourceExt;
use serde::Deserialize;
use telegram::Telegram;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    BackupFailed,
    BackupWarning,
    BackupSucceeded,
    RestoreFailed,
    PruneFailed,
    CheckFailed,
    PlanInvalid,
}

impl Event {
    fn message(self, plan: &BackupPlan) -> String {
        format!(
            "{}/{} {self:?}",
            plan.namespace().unwrap_or_default(),
            plan.name_any()
        )
    }

    pub const fn failure(operation: Operation) -> Self {
        match operation {
            Operation::Backup => Self::BackupFailed,
            Operation::Prune => Self::PruneFailed,
            Operation::Check => Self::CheckFailed,
        }
    }
}

#[derive(Default)]
pub struct Alerts {
    telegram: Option<Telegram>,
}

impl Alerts {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            telegram: Telegram::from_env()?,
        })
    }

    pub async fn notify(&self, plan: &BackupPlan, event: Event, detail: &str) {
        if let Some(telegram) = &self.telegram
            && telegram.events.contains(&event)
            && let Err(e) = telegram
                .send(&format!("{}\n{detail}", event.message(plan)))
                .await
        {
            eprintln!("Telegram notification failed for {}: {e}", plan.name_any());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::example;

    #[test]
    fn failure_messages_identify_the_plan_and_operation() {
        let plan = example("advanced/deployment");
        assert_eq!(
            Event::PlanInvalid.message(&plan),
            "wordpress/wordpress PlanInvalid"
        );
        for (operation, message) in [
            (Operation::Backup, "wordpress/wordpress BackupFailed"),
            (Operation::Prune, "wordpress/wordpress PruneFailed"),
            (Operation::Check, "wordpress/wordpress CheckFailed"),
        ] {
            assert_eq!(Event::failure(operation).message(&plan), message);
        }
    }
}
