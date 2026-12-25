use envtest::{Environment, Server};
use k8s_openapi::api::{
    batch::v1::CronJob,
    core::v1::{Namespace, Node, ServiceAccount},
};
use kube::{
    Api, ResourceExt,
    api::{ListParams, Patch, PatchParams, PostParams},
};
use kuberestic::{
    BackupPlan, ContextData,
    fixtures::{example, settings},
};
use serde_json::Value;

pub const NAME: &str = "maintenance";

pub struct Fixture {
    _server: Server,
    pub plans: Api<BackupPlan>,
    jobs: Api<CronJob>,
    pub controller: ContextData,
    pub created: BackupPlan,
}

impl Fixture {
    pub async fn start() -> Self {
        let mut env = Environment::default()
            .with_crds_from_paths(vec![test_support::paths::crd().display().to_string()])
            .unwrap();
        env.binary_assets_settings.download_binary_assets_version = Some("1.37.0".into());
        let server = env.create().await.unwrap();
        let client = server.client().unwrap();
        let mut namespace = Namespace::default();
        namespace.metadata.name = Some("demo".into());
        Api::<Namespace>::all(client.clone())
            .create(&PostParams::default(), &namespace)
            .await
            .unwrap();

        let mut account = ServiceAccount::default();
        account.metadata.name = Some("kuberestic-worker".into());
        Api::<ServiceAccount>::namespaced(client.clone(), "demo")
            .create(&PostParams::default(), &account)
            .await
            .unwrap();
        let mut node = Node::default();
        node.metadata.name = Some("worker-1".into());
        Api::<Node>::all(client.clone())
            .create(&PostParams::default(), &node)
            .await
            .unwrap();
        let plans = Api::namespaced(client.clone(), "demo");
        let mut plan = BackupPlan::new(NAME, example("advanced/maintenance").spec);
        plan.spec.suspend = true;
        let created = plans.create(&PostParams::default(), &plan).await.unwrap();
        Self {
            _server: server,
            plans,
            jobs: Api::namespaced(client.clone(), "demo"),
            controller: ContextData::new(client, settings()),
            created,
        }
    }

    pub async fn patch(&self, patch: Value) -> kube::Result<BackupPlan> {
        self.plans
            .patch(NAME, &PatchParams::default(), &Patch::Merge(patch))
            .await
    }

    pub async fn reconcile(&self) -> BackupPlan {
        let plan = self.plans.get(NAME).await.unwrap();
        self.controller.reconcile(&plan).await.unwrap();
        self.plans.get(NAME).await.unwrap()
    }

    pub async fn initialize(&self) -> BackupPlan {
        // The first reconciliation installs the finalizer.
        self.controller.reconcile(&self.created).await.unwrap();
        self.reconcile().await
    }

    pub async fn schedules(&self) -> Vec<(String, Option<bool>)> {
        let jobs = self.jobs.list(&ListParams::default()).await.unwrap();
        let mut schedules: Vec<_> = jobs
            .iter()
            .map(|job| {
                (
                    job.labels()["kuberestic.io/operation"].clone(),
                    job.spec.suspend,
                )
            })
            .collect();
        schedules.sort_unstable();
        schedules
    }
}
