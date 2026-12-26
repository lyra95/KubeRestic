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
    queue: Option<tokio::sync::mpsc::Sender<String>>,
    events: Vec<Event>,
}

impl Alerts {
    pub fn from_env() -> anyhow::Result<Self> {
        let Some(telegram) = Telegram::from_env()? else {
            return Ok(Self::default());
        };
        let events = telegram.events.clone();
        let (queue, mut receiver) = tokio::sync::mpsc::channel::<String>(64);
        tokio::spawn(async move {
            while let Some(message) = receiver.recv().await {
                if let Err(e) = telegram.send(&message).await {
                    eprintln!(
                        "Telegram notification failed for {}: {e}",
                        message.lines().next().unwrap_or_default()
                    );
                }
            }
        });
        Ok(Self {
            queue: Some(queue),
            events,
        })
    }

    pub fn notify(&self, plan: &BackupPlan, event: Event, detail: &str) {
        if let Some(queue) = &self.queue
            && self.events.contains(&event)
            && queue
                .try_send(format!("{}\n{detail}", event.message(plan)))
                .is_err()
        {
            eprintln!("Telegram queue full or closed for {}", plan.name_any());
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
