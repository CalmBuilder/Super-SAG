use super::{control, guarded, header, Arc, CancellationToken, Http, HttpResponse, Method, Request, Incoming, SocketAddr, StatusCode};
use super::super::{access::KeyScope, dispatch, mcp, response, ApiError};
use sag_protocol::types::ModelAuthMode;
use serde_json::json;
use tokio::time::Instant;

fn unauthorized(id: &str, mcp: bool) -> HttpResponse {
    let mut response = ApiError::unauthorized().response(id);
    if mcp { response.headers_mut().insert(header::WWW_AUTHENTICATE,hyper::http::HeaderValue::from_static("Bearer")); }
    response
}

pub(super) async fn handle(http: &Arc<Http>, mut request: Request<Incoming>, local: SocketAddr,
    id: &str, disconnected: CancellationToken) -> anyhow::Result<HttpResponse> {
    let started = Instant::now();
    let path = request.uri().path().to_owned();
    let is_mcp = path == "/mcp";
    let secret = request.headers().get(header::AUTHORIZATION).and_then(|value|value.to_str().ok())
        .and_then(|value|value.split_once(' ')).filter(|(scheme,secret)|scheme.eq_ignore_ascii_case("Bearer") && !secret.is_empty())
        .map(|(_,secret)|secret.to_owned());
    let Some(secret) = secret else { return Ok(unauthorized(id,is_mcp)); };
    let worker = http.clone();
    let request_id = id.to_owned();
    let action = control::events::program_action(&path);
    let scoped = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let caller = match worker.control.api_key_scope(&secret, &request_id, action) {
            Ok(caller) => caller,
            Err(error) if matches!(error.downcast_ref::<control::Rejected>(),Some(control::Rejected(401|403|409,_,_))) => return Ok(None),
            Err(error) => return Err(error),
        };
        let permit = worker.admission.enter(&caller.tenant_id, &request_id)?;
        let (service, access) = worker.library.search_access(&worker.control, &caller)?;
        Ok(Some((caller, service, access, permit)))
    }).await??;
    let Some((caller, service, access, permit)) = scoped else {
        return Ok(unauthorized(id, is_mcp));
    };
    if access.folders.is_empty() { return Err(control::denied()); }
    let access = KeyScope::enterprise(http.control.clone(),caller.clone(),access);
    let cancel = CancellationToken::new();
    let _stop_on_drop = cancel.clone().drop_guard();
    let result = if is_mcp {
        let host = request.headers().get(header::HOST).and_then(|value|value.to_str().ok()).map(str::to_owned);
        request.headers_mut().remove(header::AUTHORIZATION);
        guarded(http,&caller,&disconnected,&cancel,async {
            Ok(mcp::handle(request,service,access,cancel.clone(),started,id,local,host).await)
        }).await
    } else if path == "/v1/status" && request.method() == Method::GET {
        guarded(http,&caller,&disconnected,&cancel,async {
            let settings = service.store.settings()?;
            let configured = !settings.jev.model.trim().is_empty() &&
                (settings.jev.auth_mode == ModelAuthMode::None || crate::models::has_secret(&service.data_dir,"jev")?);
            let value = access.status_roots(&service.store).map(|roots|response(StatusCode::OK,json!({
                "version":sag_protocol::BUILD_VERSION,"api":{"enabled":true,"running":true},
                "decision_configured":configured,"roots":roots
            })));
            Ok(value)
        }).await
    } else {
        guarded(http,&caller,&disconnected,&cancel,async {
            Ok(dispatch(request,service,access,cancel.clone(),started,id).await.map(|value|response(StatusCode::OK,value)))
        }).await
    };
    match result {
        Ok(Ok(response)) => Ok(permit.hold(response)),
        Ok(Err(error)) => Ok(error.response(id)),
        Err(error) => {
            if error.downcast_ref::<control::Rejected>().is_some() { return Ok(unauthorized(id,is_mcp)); }
            Err(error)
        }
    }
}
