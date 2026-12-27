use k8s_openapi::api::{
    apps::v1::{Deployment, StatefulSet},
    batch::v1::CronJob,
};
use kube::{Api, Client, api::ListParams};
use kube_fake_client::ClientBuilder;
use kuberestic_operator::{
    BackupPlan, ContextData,
    fixtures::{example, settings},
};
use serde_json::{Value, json};
use test_support::fixtures::wordpress_deployment;

const NS: &str = "wordpress";

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Cluster {
    pub plan: Value,
    pub app: Value,
    pub worker: Value,
    pub jobs: Vec<Value>,
    pub app_pods: Vec<Value>,
}

impl Cluster {
    pub fn new() -> Self {
        let p = example("advanced/deployment");
        let app = wordpress_deployment().unwrap();
        Self {
            plan: json!(p),
            app: json!(app),
            worker: Value::Null,
            jobs: vec![],
            app_pods: vec![],
        }
    }

    // Each branch of the model owns a snapshot. Rebuild the client to isolate writes.
    pub async fn client(&self) -> Client {
        let mut objects = vec![
            self.plan.clone(),
            self.app.clone(),
            json!({
                "apiVersion":"v1", "kind":"ServiceAccount",
                "metadata":{"name":"kuberestic-worker","namespace":NS,"uid":"worker-account"}
            }),
            json!({"apiVersion":"v1","kind":"Node","metadata":{"name":"worker-1"}}),
            json!({
                "apiVersion": "v1",
                "kind": "PersistentVolumeClaim",
                "metadata": {
                    "name": "data-wordpress-0",
                    "namespace": NS,
                    "uid": "claim-1"
                },
                "spec": { "accessModes": ["ReadWriteOnce"] }
            }),
        ];
        objects.extend(self.jobs.clone());
        objects.extend(self.app_pods.clone());
        if !self.worker.is_null() {
            objects.push(self.worker.clone());
        }
        ClientBuilder::new()
            .with_resource::<k8s_openapi::api::authorization::v1::SubjectAccessReview>()
            .with_interceptor_funcs(
                kube_fake_client::interceptor::Funcs::new().create(|request| {
                    if request.object["kind"] == "SubjectAccessReview" {
                        let mut response = request.object.clone();
                        response["status"] = json!({"allowed":true});
                        return Ok(Some(response));
                    }
                    Ok(None)
                }),
            )
            .with_resource::<BackupPlan>()
            .with_status_subresource::<BackupPlan>()
            .with_runtime_objects(objects)
            .build()
            .await
            .unwrap()
    }

    pub async fn reconcile(&mut self) {
        let client = self.client().await;
        let plans = Api::<BackupPlan>::namespaced(client.clone(), NS);
        let cached = plans.get(NS).await.unwrap();
        ContextData::new(client.clone(), settings())
            .reconcile(&cached)
            .await
            .unwrap();

        self.plan = json!(plans.get_opt(NS).await.unwrap());
        self.app = if self.app["kind"] == "StatefulSet" {
            json!(
                Api::<StatefulSet>::namespaced(client.clone(), NS)
                    .get(NS)
                    .await
                    .unwrap()
            )
        } else {
            json!(
                Api::<Deployment>::namespaced(client.clone(), NS)
                    .get(NS)
                    .await
                    .unwrap()
            )
        };
        let jobs = Api::<CronJob>::namespaced(client, NS)
            .list(&ListParams::default())
            .await
            .unwrap();
        self.jobs = jobs.items.into_iter().map(|job| json!(job)).collect();
        self.jobs.sort_by(|a, b| {
            a["metadata"]["name"]
                .as_str()
                .cmp(&b["metadata"]["name"].as_str())
        });

        // Generated metadata must not turn equivalent model states into new branches.
        for job in &mut self.jobs {
            job["metadata"].as_object_mut().unwrap().remove("uid");
        }
        for object in [&mut self.plan, &mut self.app]
            .into_iter()
            .chain(&mut self.jobs)
        {
            if let Some(meta) = object.get_mut("metadata").and_then(Value::as_object_mut) {
                for field in ["resourceVersion", "creationTimestamp", "managedFields"] {
                    meta.remove(field);
                }
            }
        }
    }

    pub fn add_app_pod(&mut self) {
        self.app_pods.push(json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {
                "name": "app",
                "namespace": "wordpress",
                "labels": { "app": "wordpress" }
            }
        }));
    }

    pub async fn validated_worker(&mut self) {
        self.reconcile().await;
        self.reconcile().await;
        self.start_worker();
        self.reconcile().await;
        self.complete("validate", 0);
        self.reconcile().await;
    }

    pub fn phase(&self) -> String {
        if self.plan.is_null() {
            return "Deleted".into();
        }
        self.plan["status"]["phase"].as_str().unwrap().into()
    }
    pub fn start_worker(&mut self) {
        let mut worker = self.jobs[0]["spec"]["jobTemplate"]["spec"]["template"].clone();
        worker["kind"] = json!("Pod");
        worker["apiVersion"] = json!("v1");
        worker["metadata"]["namespace"] = json!(NS);
        worker["metadata"]["name"] = json!("worker");
        worker["metadata"]["uid"] = json!("test-pod");
        worker["status"] = json!({
            "phase":"Pending",
            "initContainerStatuses":[{
                "name":"validate","ready":false,"restartCount":0,"image":"worker","imageID":"worker",
                "state":{"running":{}}
            }]
        });
        self.worker = worker;
    }
    pub fn complete(&mut self, name: &str, code: i32) {
        let status = json!({
            "name": name,
            "ready": false,
            "restartCount": 0,
            "image": "worker",
            "imageID": "worker",
            "state": { "terminated": { "exitCode": code } }
        });
        if self.worker["status"]["initContainerStatuses"].is_null() {
            self.worker["status"]["initContainerStatuses"] = json!([]);
        }
        self.worker["status"]["initContainerStatuses"]
            .as_array_mut()
            .unwrap()
            .retain(|item| item["name"] != name);
        self.worker["status"]["initContainerStatuses"]
            .as_array_mut()
            .unwrap()
            .push(status);
    }
}
