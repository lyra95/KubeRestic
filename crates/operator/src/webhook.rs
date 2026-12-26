use crate::{Settings, api::BackupPlan, controller::jobs, source};
use anyhow::{Context, Result};
use axum::{Json, Router, extract::State, routing::post};
use kube::{
    Api, Client,
    core::{
        DynamicObject,
        admission::{AdmissionRequest, AdmissionResponse, AdmissionReview},
    },
};
use std::{net::SocketAddr, sync::Arc};

#[derive(Clone)]
struct Validator {
    client: Client,
    settings: Arc<Settings>,
}

impl Validator {
    async fn check(&self, mut plan: BackupPlan, request_uid: String) -> Result<()> {
        let source = source::resolve(&self.client, &self.settings, &plan).await?;
        let ns = plan
            .metadata
            .namespace
            .as_deref()
            .context("missing namespace")?;
        // New plans have no persisted UID. Use the admission request UID only for dry runs.
        plan.metadata.uid.get_or_insert(request_uid);
        crate::access::preflight(&self.client, &self.settings, &plan).await?;
        let desired = jobs::schedules(&self.settings, &plan, &source)?;
        jobs::preflight(&Api::namespaced(self.client.clone(), ns), &desired).await
    }
}

async fn validate(
    State(state): State<Validator>,
    Json(review): Json<AdmissionReview<BackupPlan>>,
) -> Json<AdmissionReview<DynamicObject>> {
    let Ok(mut request): Result<AdmissionRequest<BackupPlan>, _> = review.try_into() else {
        return Json(AdmissionResponse::invalid("missing request").into_review());
    };
    let response = AdmissionResponse::from(&request);
    let Some(mut plan) = request.object.take() else {
        return Json(response.deny("missing BackupPlan").into_review());
    };
    plan.metadata.namespace = request.namespace;
    let response = match state.check(plan, request.uid).await {
        Ok(()) => response,
        Err(e) => response.deny(jobs::validation_message(&e)),
    };
    Json(response.into_review())
}

pub async fn serve(
    client: Client,
    settings: Arc<Settings>,
    manager: crate::tls::Manager,
    mut active: crate::tls::Active,
) -> Result<()> {
    let app = router(client, settings);
    let addr = SocketAddr::from(([0, 0, 0, 0], 8443));
    let server =
        axum_server::bind_rustls(addr, active.config.clone()).serve(app.into_make_service());
    tokio::select! {
        result = server => Ok(result?),
        () = manager.refresh(&mut active) => Ok(()),
    }
}

pub fn router(client: Client, settings: Arc<Settings>) -> Router {
    Router::new()
        .route("/validate", post(validate))
        .with_state(Validator { client, settings })
}
