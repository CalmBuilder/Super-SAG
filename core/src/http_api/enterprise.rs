use super::{listen_http, response, web, ApiError, HttpResponse};
use crate::enterprise::{
    control::{self, attempts::{Gate, Limit}, events, Control, Rejected, Scope, Session},
    library::{
        FolderCreation, KeyCreate, KeyRevoke, KeyUpdate, Permissions, QuestionDraft, Rename,
        SearchAccess, SourceRevision, StoredChat, Upload,
    },
};
use anyhow::{anyhow, ensure, Result};
use http_body_util::{BodyExt, Limited, StreamBody};
use hyper::{
    body::{Bytes, Frame, Incoming},
    header, Method, Request, Response, StatusCode,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    num::NonZeroU16,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::{
    net::TcpListener,
    sync::{mpsc, Semaphore},
    task::JoinSet,
};
use tokio_rustls::{rustls, TlsAcceptor};
use tokio_util::sync::CancellationToken;

mod admission;
use crate::enterprise::shared_model::Guard as SharedGuard;
mod organizations;
mod audit;
mod operations;
mod settings;
mod workspace;
mod notes;
mod explore;
mod program;
mod delegation;
mod identity;
mod cli;
mod online;
mod artifact;
mod fold;

const COOKIE: &str = "sag_enterprise";
const TLS_CONNECTION_LIMIT_ENV: &str = "SAG_ENTERPRISE_TLS_CONNECTION_LIMIT";
const HTTP_CONNECTION_LIMIT_ENV: &str = "SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT";

fn listener_limit(name: &str) -> Result<u16> {
    match std::env::var(name) {
        Err(std::env::VarError::NotPresent) => Ok(1024),
        value => value
            .ok()
            .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|value| value.parse::<NonZeroU16>().ok())
            .map(NonZeroU16::get)
            .ok_or_else(|| anyhow!("{name} 必须是 1 到 65535 之间的整数")),
    }
}

#[cfg(feature = "test-fault-injection")]
async fn hold_download_frame(marker: PathBuf, disconnected: &CancellationToken) -> bool {
    if tokio::fs::write(marker.with_extension("ready"), []).await.is_err() {
        return false;
    }
    let release = marker.with_extension("release");
    tokio::select! {
        _ = disconnected.cancelled() => false,
        result = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match tokio::fs::try_exists(&release).await {
                    Ok(true) => return true,
                    Ok(false) => tokio::time::sleep(Duration::from_millis(10)).await,
                    Err(_) => return false,
                }
            }
        }) => result.unwrap_or(false),
    }
}

fn session_ttl_seconds() -> Result<u32> {
    const NAME: &str = "SAG_ENTERPRISE_SESSION_TTL_SECONDS";
    let Some(raw) = std::env::var_os(NAME) else {
        return Ok(control::DEFAULT_SESSION_SECONDS);
    };
    raw.to_str()
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (900..=control::DEFAULT_SESSION_SECONDS).contains(n))
        .ok_or_else(|| anyhow!("{NAME} 必须是 900 到 43200 之间的整数"))
}

struct Http {
    identity: identity::Manager,
    admission: Arc<admission::Admission>,
    metrics: Arc<operations::Metrics>,
    session_seconds: u32,
    snapshots: control::audit::Snapshots,
    control: Arc<Control>,
    library: crate::enterprise::library::Library,
    origin: Option<String>,
    direct_tls: bool,
    passwords: Arc<Gate>,
    undo: Mutex<HashMap<String, workspace::ChatUndo>>,
    summary_sources: Mutex<SummaryTickets>,
    graphs: Mutex<HashMap<String, explore::GraphTicket>>,
    history_locks: Mutex<HashMap<(String, String), Weak<tokio::sync::RwLock<()>>>>,
    tenant_history_locks: Mutex<HashMap<String, Weak<tokio::sync::RwLock<()>>>>,
    artifact_tickets: Mutex<HashMap<String, artifact::Ticket>>,
}

impl Http {
    fn tenant_history_lock(&self, caller: &Scope) -> Result<Arc<tokio::sync::RwLock<()>>> {
        let mut locks = self.tenant_history_locks.lock().map_err(|_| control::stale())?;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(&caller.tenant_id).and_then(Weak::upgrade) { return Ok(lock); }
        let lock = Arc::new(tokio::sync::RwLock::new(()));
        locks.insert(caller.tenant_id.clone(), Arc::downgrade(&lock));
        Ok(lock)
    }

    fn history_lock(&self, caller: &Scope) -> Result<Arc<tokio::sync::RwLock<()>>> {
        let mut locks = self.history_locks.lock().map_err(|_| control::stale())?;
        locks.retain(|_, lock| lock.strong_count() > 0);
        let key = (caller.tenant_id.clone(), caller.member_id.clone());
        if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) { return Ok(lock); }
        let lock = Arc::new(tokio::sync::RwLock::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        Ok(lock)
    }
}

#[derive(Clone)]
struct SummarySource {
    session: String,
    tenant: String,
    scope_version: i64,
    acl_version: i64,
    candidate: sag_protocol::types::Candidate,
    source: SourceRevision,
}

// Creation and eviction are serialized by Http::summary_sources. Reads never
// extend the lifetime, so expired tickets always form a prefix of the queue.
#[derive(Default)]
struct SummaryTickets {
    by_id: HashMap<String, (Instant, SummarySource)>,
    order: std::collections::VecDeque<String>,
}

impl SummaryTickets {
    const LIMIT: usize = 4096;
    const TTL: Duration = Duration::from_secs(1800);

    fn insert(&mut self, source: SummarySource) -> String {
        let now = Instant::now();
        while let Some(id) = self.order.front() {
            if self.order.len() < Self::LIMIT && now.duration_since(self.by_id[id].0) < Self::TTL {
                break;
            }
            self.by_id.remove(id);
            self.order.pop_front();
        }
        let id = control::id();
        self.order.push_back(id.clone());
        self.by_id.insert(id.clone(), (now, source));
        id
    }

    fn get(&self, id: &str) -> Option<&SummarySource> {
        let (created, source) = self.by_id.get(id)?;
        (created.elapsed() < Self::TTL).then_some(source)
    }
}

pub async fn serve_enterprise(
    data: PathBuf,
    listen: SocketAddr,
    origin: Option<String>,
    stop: CancellationToken,
) -> Result<()> {
    serve_enterprise_inner(data, listen, origin, None, listener_limit(HTTP_CONNECTION_LIMIT_ENV)?, stop).await
}

/// Direct TLS for the Linux enterprise listener. The existing loopback HTTP
/// entry remains available for deployments using their own HTTPS proxy.
pub async fn serve_enterprise_tls(
    data: PathBuf,
    listen: SocketAddr,
    origin: String,
    certificate: PathBuf,
    private_key: PathBuf,
    stop: CancellationToken,
) -> Result<()> {
    use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
    let connection_limit = listener_limit(TLS_CONNECTION_LIMIT_ENV)?;
    let certificates = CertificateDer::pem_file_iter(&certificate)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    ensure!(!certificates.is_empty(), "HTTPS 证书文件中没有证书");
    let key = PrivateKeyDer::from_pem_file(&private_key)?;
    let config = rustls::ServerConfig::builder_with_provider(
        Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
    )
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(certificates, key)?;
    let tls = TlsAcceptor::from(Arc::new(config));
    serve_enterprise_inner(data, listen, Some(origin), Some(tls), connection_limit, stop).await
}

async fn serve_enterprise_inner(
    data: PathBuf,
    listen: SocketAddr,
    origin: Option<String>,
    tls: Option<TlsAcceptor>,
    connection_limit: u16,
    stop: CancellationToken,
) -> Result<()> {
    let session_seconds = session_ttl_seconds()?;
    let origin = origin.as_deref().map(web::external_origin).transpose()?;
    ensure!(
        origin
            .as_ref()
            .is_none_or(|origin| origin.starts_with("https://")),
        "企业外部网页地址须使用 HTTPS"
    );
    ensure!(
        tls.is_some() || listen.ip().is_loopback(),
        "企业服务内部 HTTP 只能监听回环地址；请通过 HTTPS 反向代理提供外部访问"
    );
    ensure!(tls.is_none() || origin.is_some(), "直接提供 HTTPS 时必须指定浏览器访问地址");
    let control = Control::open(&data)?;
    let _instance = crate::cli_service::lock_instance(&control.data)?;
    control.reconcile_exports()?;
    crate::enterprise::library::recover_all_file_intents(&control)?;
    ensure!(web::available(), "请先构建包含 Web 页面的开发版 CLI");
    let listener = TcpListener::bind(listen).await?;
    if tls.is_some() {
        println!("企业直连 HTTPS 连接上限：{connection_limit}");
    } else {
        println!("企业回环 HTTP 连接上限：{connection_limit}");
    }
    println!(
        "企业知识库：{}",
        origin
            .clone()
            .unwrap_or_else(|| format!("http://{}", listener.local_addr().unwrap()))
    );
    let base = origin.clone().unwrap_or_else(|| format!("http://{}",listener.local_addr().unwrap()));
    let http = Arc::new(Http {
        identity: identity::Manager::load(&control, &base)?,
        admission: admission::Admission::load(&control, connection_limit)?,
        metrics: Default::default(),
        session_seconds,
        snapshots: Default::default(),
        control: Arc::new(control),
        library: Default::default(),
        origin,
        direct_tls: tls.is_some(),
        passwords: Arc::default(),
        undo: Default::default(),
        summary_sources: Default::default(),
        graphs: Default::default(),
        history_locks: Default::default(),
        tenant_history_locks: Default::default(),
        artifact_tickets: Default::default(),
    });
    let online_stop = stop.child_token();
    let retention = tokio::spawn(audit::schedule(http.control.clone(),online_stop.clone()));
    let online_scheduler = tokio::spawn(online::schedule(http.clone(), online_stop.clone()));
    let artifact_stop = stop.child_token();
    let artifact_scheduler = tokio::spawn(artifact::schedule(http.clone(), artifact_stop.clone()));
    let state = http.clone();
    let handler = move |request: Request<Incoming>, disconnected, local| {
        let http = state.clone();
        async move {
            let request_id = uuid::Uuid::new_v4().to_string();
            let peer = request.extensions().get::<SocketAddr>().expect("TCP peer").ip();
            let _audit = events::RequestAudit::new(&request_id, peer);
            let action = match request.uri().path() {
                "/enterprise/audit"|"/enterprise/platform/audit" if audit::is_export(request.uri().query().unwrap_or_default()) => "audit_export",
                "/enterprise/jobs/resume" if request.method()==Method::POST => "job_resumed",
                "/enterprise/login" => "login",
                "/enterprise/auth/oidc/callback" => "oidc_login",
                "/enterprise/auth/oidc/bind" => "oidc_bound",
                "/enterprise/auth/oidc/unbind" => "oidc_unbound",
                "/enterprise/platform/concurrency" => "concurrency_management",
                "/enterprise/platform/apps" => "application_management",
                "/enterprise/platform/identity" => "identity_management",
                "/enterprise/access" => "delegation_management",
                "/enterprise/password/change" => "password_changed",
                "/enterprise/platform/user/reset-password" => "password_reset",
                "/enterprise/sessions/revoke-others" => "sessions_revoked",
                "/enterprise/download-policy" if request.method()==Method::POST => "original_download_policy_changed",
                "/enterprise/folder/shares" if request.method()==Method::POST => "folder_share_change",
                "/enterprise/folder/permissions" if request.method()==Method::POST => "folder_acl_changed",
                path if path=="/enterprise/organizations" || path.starts_with("/enterprise/organizations/") => "organization_access",
                "/enterprise/invite" => "member_invited",
                "/enterprise/accept" => "membership_accepted",
                "/enterprise/api/keys/create" => "api_key_created",
                "/enterprise/api/keys/update" => "api_key_scope_changed",
                "/enterprise/api/keys/revoke" => "api_key_revoked",
                "/enterprise/platform/users" if request.method()==Method::POST => "user_created",
                "/enterprise/platform/tenants" if request.method()==Method::POST => "tenant_created",
                path if path.starts_with("/v1/") || path=="/mcp" => events::program_action(path),
                _ => "access",
            };
            // Only the configured HTTPS authority can identify the proxy path.
            // Forwarded headers are not trusted on the loopback listener.
            let https = http.direct_tls || request.headers().get(header::HOST)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|host| https_authority(&http, host));
            let health = request.method() == Method::GET && request.uri().path() == "/enterprise/health";
            let mut reauth=false;
            let mut response = match route(&http, request, local, &request_id, disconnected).await {
                Ok(result) => result,
                Err(error) => {
                    reauth=matches!(error.downcast_ref::<Rejected>(),Some(Rejected(_,"reauthentication_failed",_)));
                    if let Some(limit) = error.downcast_ref::<Limit>() {
                        let (code, seconds) = match limit {
                            Limit::Busy => ("busy", 1),
                            Limit::Cooldown(seconds) => ("account_cooldown", *seconds),
                        };
                        let mut reply = ApiError::new(StatusCode::TOO_MANY_REQUESTS, code, limit).response(&request_id);
                        reply.headers_mut().insert(header::RETRY_AFTER, seconds.into());
                        reply
                    } else {
                        api_error(error).response(&request_id)
                    }
                },
            };
            let status=response.status().as_u16();
            if status >= 400 { http.metrics.reject(&request_id); }
            // Health checks must not access the database, even for a bad Host.
            if !health && (matches!(status,401|403|429) || (action=="audit_export" && matches!(status,400|409)) || (matches!(action,"password_changed"|"password_reset"|"job_resumed") && matches!(status,400|404|409))) {
                events::rejection(http.control.clone(),&request_id,action,status,reauth).await;
            }
            let headers = response.headers_mut();
            // A different login or logout supersedes any in-flight OIDC redirect.
            if headers.get_all(header::SET_COOKIE).iter()
                .any(|h|h.to_str().is_ok_and(|s|s.starts_with(&format!("{COOKIE}=")))) {
                headers.append(header::SET_COOKIE,identity::transaction_cookie("",https).expect("fixed cookie"));
            }
            headers.insert("x-request-id", request_id.parse().unwrap());
            headers.insert("x-content-type-options", header::HeaderValue::from_static("nosniff"));
            headers.entry(header::CACHE_CONTROL).or_insert(header::HeaderValue::from_static("no-store"));
            if https {
                headers.insert("strict-transport-security", header::HeaderValue::from_static("max-age=31536000"));
            }
            response
        }
    };
    let slots = Arc::new(Semaphore::new(usize::from(connection_limit)));
    #[cfg(target_os = "linux")]
    let monitor = if tls.is_some() && std::env::var_os("SAG_ENTERPRISE_MANAGED").as_deref() == Some(std::ffi::OsStr::new("1")) {
        Some(operations::monitor(data.join(".launcher"), http.metrics.clone(), http.admission.clone(), slots.clone(), connection_limit, online_stop.clone())?)
    } else { None };
    let checkpoint = tokio::spawn(admission::checkpoint(http.admission.clone(), http.control.clone(), online_stop.clone()));
    let result = match tls {
        Some(acceptor) => {
            listen_https(listener, stop, acceptor, slots, handler).await
        }
        None => listen_http(listener, stop, connection_limit, handler).await,
    };
    online_stop.cancel();
    #[cfg(target_os = "linux")]
    if let Some(thread) = monitor { let _ = thread.join(); }
    artifact_stop.cancel();
    retention.await?;
    online_scheduler.await?;
    artifact_scheduler.await?;
    http.library.finish().await?;
    checkpoint.await??;
    result
}

async fn listen_https<F, H>(
    listener: TcpListener,
    stop: CancellationToken,
    acceptor: TlsAcceptor,
    connections: Arc<Semaphore>,
    handler: F,
) -> Result<()>
where
    F: Fn(Request<Incoming>, CancellationToken, SocketAddr) -> H + Clone + Send + 'static,
    H: std::future::Future<Output = HttpResponse> + Send + 'static,
{
    let mut jobs = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            accepted = super::accept_connection(&listener) => {
                let (stream, peer) = accepted?;
                let Ok(permit) = connections.clone().try_acquire_owned() else { continue };
                let local = stream.local_addr()?;
                let handler = handler.clone();
                let acceptor = acceptor.clone();
                let shutdown = stop.clone();
                jobs.spawn(async move {
                    let _permit = permit;
                    let stream = tokio::select! {
                        _ = shutdown.cancelled() => return,
                        result = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)) => {
                            match result { Ok(Ok(stream)) => stream, _ => return }
                        }
                    };
                    let disconnected = CancellationToken::new();
                    let _guard = disconnected.clone().drop_guard();
                    let disconnect = disconnected.clone();
                    let service = hyper::service::service_fn(move |mut request: Request<Incoming>| {
                        request.extensions_mut().insert(peer);
                        let response = handler(request, disconnected.clone(), local);
                        async move { Ok::<_, std::convert::Infallible>(response.await) }
                    });
                    let mut builder = hyper::server::conn::http1::Builder::new();
                    builder.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(10));
                    let connection = builder.serve_connection(TokioIo::new(stream), service);
                    tokio::pin!(connection);
                    let result = tokio::select! {
                        _ = disconnect.cancelled() => return,
                        result = &mut connection => result,
                        _ = shutdown.cancelled() => {
                            connection.as_mut().graceful_shutdown();
                            tokio::select! {
                                _ = disconnect.cancelled() => return,
                                result = &mut connection => result,
                            }
                        },
                    };
                    disconnect.cancel();
                    if let Err(error) = result {
                        if !error.is_incomplete_message() && !error.is_closed() {
                            eprintln!("企业 HTTPS 连接结束：{error}");
                        }
                    }
                });
            },
            result = jobs.join_next(), if !jobs.is_empty() => { result.unwrap()?; },
        }
    }
    drop(listener);
    while let Some(result) = jobs.join_next().await { result?; }
    Ok(())
}

fn api_error(error: anyhow::Error) -> ApiError {
    if let Some(Rejected(status, code, message)) = error.downcast_ref::<Rejected>() {
        return ApiError::new(
            StatusCode::from_u16(*status).expect("known HTTP status"),
            code,
            message,
        );
    }
    // Only the fixed stale-revision diagnostic may cross this boundary.
    // Authorization failures above must keep their original classification.
    if error.downcast_ref::<crate::text::table::aggregate::Problem>()
        .is_some_and(|p| p.0 == crate::text::table::aggregate::STALE.0)
    {
        return ApiError::new(
            StatusCode::CONFLICT,
            "statistics_source_changed",
            crate::text::table::aggregate::STALE.0,
        );
    }
    if error.is::<crate::models::DecisionRequestError>() {
        eprintln!("企业检索模型请求失败：{error:#}");
        return ApiError::new(
            StatusCode::BAD_GATEWAY,
            "decision_request_failed",
            "检索模型请求失败，请检查租户评分服务配置",
        );
    }
    eprintln!("企业请求失败：{error:#}");
    ApiError::internal("企业操作失败")
}

#[cfg(test)]
mod statistics_error_tests {
    use super::*;

    #[test]
    fn only_typed_stale_statistics_report_a_source_change() {
        use crate::text::table::aggregate::STALE;
        let error = api_error(anyhow::Error::new(STALE).context("private path"));
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "statistics_source_changed");
        assert_eq!(error.message, STALE.0);
        let unrelated = api_error(anyhow::anyhow!("{}", STALE.0));
        assert_eq!(unrelated.code, "internal_error");
        assert_eq!(api_error(control::stale()).code, "scope_changed");
        assert_eq!(api_error(control::denied()).code, "forbidden");
    }
}

fn https_authority(http: &Http, host: &str) -> bool {
    http.origin.as_ref().is_some_and(|configured| {
        web::external_origin(&format!("https://{host}")).is_ok_and(|actual| &actual == configured)
    })
}

fn origin(http: &Http, request: &Request<Incoming>, local: SocketAddr, program: bool) -> Result<bool> {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .ok_or_else(control::denied)?;
    let authority: hyper::http::uri::Authority = host.parse().map_err(|_| control::denied())?;
    let name = authority.host().trim_matches(['[', ']']);
    let secure = https_authority(http, host);
    if http.direct_tls && !secure { return Err(control::denied()); }
    let expected = if secure {
        http.origin.clone().expect("verified configured origin")
    } else {
        let local_host = name.eq_ignore_ascii_case("localhost")
            || name.parse::<IpAddr>().ok() == Some(local.ip());
        if !local.ip().is_loopback()
            || !local_host
            || authority.port_u16().unwrap_or(80) != local.port()
        {
            return Err(control::denied());
        }
        web::external_origin(&format!("http://{host}")).map_err(|_| control::denied())?
    };
    let request_origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    if request_origin.is_some_and(|value| value != expected)
        || !program && request.method() != Method::GET && request_origin != Some(expected.as_str())
    {
        return Err(control::denied());
    }
    Ok(secure)
}

fn cookie(request: &Request<Incoming>) -> Option<&str> {
    request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value)
        .filter(|value| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn set_cookie(response: &mut HttpResponse, token: &str, secure: bool, ttl: u32) {
    let seconds = if token.is_empty() { 0 } else { ttl };
    let secure = if secure { "; Secure" } else { "" };
    let value =
        format!("{COOKIE}={token}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}");
    response
        .headers_mut()
        .insert(header::SET_COOKIE, value.parse().expect("valid cookie"));

}

// The folder scope accepts 1,000 UUIDs (about 40 KiB of JSON).
// Keep the smaller limit on endpoints that do not accept a folder list.
const KEY_SCOPE_BODY_LIMIT: usize = 64 * 1024;

pub(super) async fn body<T: serde::de::DeserializeOwned>(request: Request<Incoming>) -> Result<T> {
    body_with_limit(request, 16 * 1024).await
}

async fn body_with_limit<T: serde::de::DeserializeOwned>(request: Request<Incoming>, limit: usize) -> Result<T> {
    if !request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.split(';').next() == Some("application/json"))
    {
        return Err(control::invalid());
    }
    let body = tokio::time::timeout(
        Duration::from_secs(15),
        Limited::new(request.into_body(), limit).collect(),
    )
    .await
    .map_err(|_| control::invalid())?
    .map_err(|_| control::invalid())?;
    serde_json::from_slice(&body.to_bytes()).map_err(|_| control::invalid())
}

fn view(control: &Control, session: &Session) -> Result<Value> {
    let acl_version = session
        .tenant_id
        .as_ref()
        .and_then(|tenant| control.scope(session, tenant, session.scope_version).ok())
        .map(|caller| caller.acl_version);
    Ok(json!({
        "login":session.login, "tenant_id":session.tenant_id, "member_id":session.member_id,
        "scope_version":session.scope_version, "acl_version":acl_version,
        "is_system_admin":session.is_system_admin, "memberships":control.memberships(session)?
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    login: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformUserState {
    login: String,
    session_version: i64,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformTenant {
    tenant_id: uuid::Uuid,
    name: String,
    owner: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformTenantState {
    tenant_id: String,
    enabled: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformNetwork {
    allow_lan_api: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Switch {
    tenant_id: String,
    scope_version: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Accept {
    member_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Invite {
    login: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeMember {
    member_id: String,
    #[serde(default, deserialize_with = "control::supplied_version")]
    acl_version: Option<i64>,
    action: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderId {
    folder_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderIndexSave {
    folder_id: String,
    options: sag_protocol::types::FolderIndexOptions,
    rebuild: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConvertedSave {
    file_id: String,
    revision: i64,
    expected_hash: String,
    body: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileAction {
    file_id: String,
    revision: Option<i64>,
    action: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    mode: String,
    page: Option<usize>,
    #[serde(default)]
    scope: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SummaryRequest {
    question: String,
    tickets: Vec<String>,
    #[serde(default)]
    reasoning_effort: Option<sag_protocol::types::ReasoningEffort>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    question: String,
    conversation_id: Option<String>,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    scope: Vec<String>,
    #[serde(default)]
    references: Vec<String>,
    replace_from: Option<usize>,
    model: Option<String>,
    #[serde(default)]
    help: bool,
    reasoning_effort: Option<sag_protocol::types::ReasoningEffort>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscardPhotos {
    ids: Vec<String>,
}

async fn route(
    http: &Arc<Http>,
    request: Request<Incoming>,
    local: SocketAddr,
    request_id: &str,
    disconnected: CancellationToken,
) -> Result<HttpResponse> {
    let path = request.uri().path().to_owned();
    let method = request.method().clone();
    let is_program = path == "/mcp" || path.starts_with("/v1/");
    let secure = origin(http, &request, local, is_program)?;
    if method == Method::GET && path == "/enterprise/health" {
        return Ok(response(StatusCode::OK, json!({"status":"ok"})));
    }
    {
        if (method==Method::POST && matches!(path.as_str(),"/enterprise/login"|"/enterprise/logout"|"/enterprise/switch"|"/enterprise/auth/oidc/bind"|"/enterprise/auth/oidc/unbind"))
            || (method==Method::GET && path=="/enterprise/auth/oidc/login") {
            http.identity.supersede(&request)?;
        }
    }
    if path=="/enterprise/auth/status" && method==Method::GET {
        let bound=if let Some(s)=cookie(&request).and_then(|key|http.control.session(key).ok()){
            http.control.read(|db|Ok(db.prepare("SELECT 1 FROM access_bindings WHERE user_id=?")?.exists([s.user_id])?))?
        }else{false};
        let provider = http.identity.active()?;
        let mut status = json!({"enabled":provider.is_some(),"bound":bound});
        if let Some(name) = provider.as_ref().map(|p| p.display_name()).filter(|s| !s.is_empty()) {
            status["name"] = json!(name);
        }
        return Ok(response(StatusCode::OK, status));
    }
    if path.starts_with("/enterprise/auth/oidc/") {
        return identity::handle(http,request,request_id,secure).await;
    }
    if path == "/v1/mcp" || path=="/v1/me" || path.starts_with("/v1/me/") || path.starts_with("/v1/knowledge/") || path.starts_with("/v1/delegation/") {
        return delegation::handle(http,request,request_id,disconnected).await;
    }
    if is_program {
        return program::handle(http,request,local,request_id,disconnected).await;
    }
    if !path.starts_with("/enterprise/") {
        if method == Method::GET {
            let mut asset = web::asset(&path, true).ok_or_else(control::missing)?;
            asset.headers_mut().insert("permissions-policy", header::HeaderValue::from_static(
                "camera=(), microphone=(), geolocation=()",
            ));
            return Ok(asset);
        }
        return Err(control::missing());
    }
    let control = &http.control;
    if path == "/enterprise/login" && method == Method::POST {
        let previous = cookie(&request).map(str::to_owned);
        let input = body::<Login>(request).await?;
        if input.login.len() > 400 || input.password.len() > 1024 {
            return Err(control::unauthenticated());
        }
        let attempt = http.passwords.begin(&input.login)?;
        let worker = http.clone();
        let id = request_id.to_owned();
        let token = tokio::task::spawn_blocking(move || {
            worker.control.login(attempt, &input.password, &id, previous.as_deref(), worker.session_seconds)
        })
        .await??;
        let mut result = response(StatusCode::OK, view(control, &control.session(&token)?)?);
        set_cookie(&mut result, &token, secure, http.session_seconds);
        return Ok(result);
    }
    let token = cookie(&request)
        .ok_or_else(control::unauthenticated)?
        .to_owned();
    if path == "/enterprise/logout" && method == Method::POST {
        control.sign_out(&token)?;
        let mut result = response(StatusCode::OK, Value::Null);
        set_cookie(&mut result, "", secure, http.session_seconds);
        return Ok(result);
    }
    let session = control.session(&token)?;
    events::identify(request_id,None,"user",&session.user_id,false);
    if path == "/enterprise/platform/identity" {
        return identity::manage(http, request, session, request_id, secure).await;
    }
    if method==Method::GET && matches!(path.as_str(),"/enterprise/audit"|"/enterprise/platform/audit") {
        return audit::handle(http.clone(),request,session,request_id.to_owned(),disconnected).await;
    }
    if method==Method::POST && matches!(path.as_str(),"/enterprise/password/change"|"/enterprise/platform/user/reset-password") {
        use control::passwords::Operation;
        let reset=path=="/enterprise/platform/user/reset-password";
        let operation=if reset {
            if !session.is_system_admin {return Err(control::denied())}
            Operation::Reset(body(request).await?)
        }else{Operation::Change(body(request).await?)};
        let worker=http.clone();
        let id=request_id.to_owned();
        let attempt = http.passwords.begin(&session.login)?;
        tokio::task::spawn_blocking(move||{
            worker.control.change_password(&session,operation,attempt,&id)
        }).await??;
        let mut result=response(StatusCode::OK,Value::Null);
        if !reset {set_cookie(&mut result,"",secure, http.session_seconds);}
        return Ok(result);
    }
    let value = match (method, path.as_str()) {
        (Method::GET, "/enterprise/sessions") => control.sessions(&session)?,
        (Method::POST, "/enterprise/sessions/revoke-others") => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Empty {}
            body::<Empty>(request).await?;
            control.revoke_others(&session,request_id)?
        }
        (Method::GET, "/enterprise/session") => view(control, &session)?,
        (Method::GET, "/enterprise/platform/concurrency") => http.admission.report(control, &session)?,
        (Method::POST, "/enterprise/platform/concurrency") => {
            http.admission.change(control, &session, body(request).await?, request_id)?
        }
        (Method::GET, "/enterprise/platform/apps") => control::delegation::platform_access(control,&session,None,request_id,http.origin.is_some())?,
        (Method::POST, "/enterprise/platform/apps") => control::delegation::platform_access(control,&session,Some(body(request).await?),request_id,http.origin.is_some())?,
        (Method::GET, "/enterprise/platform/users") => control.platform_users(&session)?,
        (Method::GET, "/enterprise/platform/user/handover") => {
            control.platform_handover(&session, &single_id(&request, "user_id")?)?
        }
        (Method::GET, "/enterprise/platform/tenants") => control.platform_tenants(&session)?,
        (Method::GET, "/enterprise/platform/network") => control.platform_network(&session)?,
        (Method::POST, "/enterprise/platform/network") => {
            let input = body::<PlatformNetwork>(request).await?;
            control.platform_set_network(&session, input.allow_lan_api, request_id)?;
            Value::Null
        }
        (Method::POST, "/enterprise/platform/users") => {
            let input = body::<Login>(request).await?;
            let permit = http.passwords.permit()?;
            let control = control.clone();
            let session = session.clone();
            let id = request_id.to_owned();
            let user = tokio::task::spawn_blocking(move || {
                let _permit=permit;
                control.platform_add_user(&session, &input.login, &input.password, &id)
            }).await??;
            json!({"id":user})
        }
        (Method::POST, "/enterprise/platform/user/state") => {
            let input = body::<PlatformUserState>(request).await?;
            control.platform_set_user_enabled(&session, &input.login, input.enabled, input.session_version, request_id)?;
            Value::Null
        }
        (Method::POST, "/enterprise/platform/tenants") => {
            let input = body::<PlatformTenant>(request).await?;
            let control = control.clone();
            let session = session.clone();
            let id = request_id.to_owned();
            tokio::task::spawn_blocking(move || control.platform_create_tenant(
                &session, input.tenant_id, &input.name, &input.owner, &id)).await??;
            Value::Null
        }
        (Method::POST, "/enterprise/platform/tenant/state") => {
            let input = body::<PlatformTenantState>(request).await?;
            control.platform_set_tenant_enabled(&session, &input.tenant_id, input.enabled, request_id)?;
            Value::Null
        }
        (Method::POST, "/enterprise/switch") => {
            let input = body::<Switch>(request).await?;
            control.switch(&session, &input.tenant_id, input.scope_version)?;
            view(control, &control.session(&token)?)?
        }
        (Method::POST, "/enterprise/accept") => {
            let input = body::<Accept>(request).await?;
            control.accept(&session, &input.member_id, request_id)?;
            view(control, &control.session(&token)?)?
        }
        (
            method,
            action,
        ) if matches!(action, "/enterprise/access" | "/enterprise/members" | "/enterprise/member/handover" | "/enterprise/invite" | "/enterprise/member" | "/enterprise/organizations")
            || action.starts_with("/enterprise/organizations/") => {
            let tenant = request
                .headers()
                .get("x-sag-tenant")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(control::stale)?;
            let version = request
                .headers()
                .get("x-sag-scope")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok())
                .ok_or_else(control::stale)?;
            let caller = control.scope(&session, tenant, version)?;
            events::identify(request_id,Some(&caller.tenant_id),"member",&caller.member_id,false);
            match (method, action) {
                (_, path) if path.starts_with("/enterprise/organizations") =>
                    organizations::route(control, &caller, request, request_id).await?,
                (Method::GET, "/enterprise/access") => control::delegation::manage(control,&caller,None,request_id)?,
                (Method::POST, "/enterprise/access") => control::delegation::manage(control,&caller,Some(body(request).await?),request_id)?,
                (Method::GET, "/enterprise/members") => json!(control.members(&caller)?),
                (Method::GET, "/enterprise/member/handover") => {
                    control.member_handover(&caller, &single_id(&request, "member_id")?)?
                }
                (Method::POST, "/enterprise/invite") => {
                    let input = body::<Invite>(request).await?;
                    json!({"member_id":control.invite(&caller,&input.login,request_id)?})
                }
                (Method::POST, "/enterprise/member") => {
                    let input = body::<ChangeMember>(request).await?;
                    control.edit_member(&caller, &input.member_id, &input.action, input.acl_version, request_id)?;
                    view(control, &control.session(&token)?)?
                }
                _ => return Err(control::missing()),
            }
        }
        _ => return library_route(http.clone(), request, &session, request_id, disconnected).await,
    };
    Ok(response(StatusCode::OK, value))
}

// The session supplies the actor and tenant. Do not accept additional or
// duplicate identity parameters on access review requests.
fn single_id(request: &Request<Incoming>, name: &str) -> Result<String> {
    let raw = request.uri().query().ok_or_else(control::invalid)?;
    let url = reqwest::Url::parse(&format!("http://local/?{raw}")).map_err(|_| control::invalid())?;
    let mut items = url.query_pairs();
    let (key, value) = items.next().ok_or_else(control::invalid)?;
    if key != name || items.next().is_some() {
        return Err(control::invalid());
    }
    uuid::Uuid::parse_str(&value).map(|id| id.to_string()).map_err(|_| control::invalid())
}

fn query(request: &Request<Incoming>, name: &str) -> Result<String> {
    let raw = request.uri().query().unwrap_or_default();
    let url =
        reqwest::Url::parse(&format!("http://local/?{raw}")).map_err(|_| control::invalid())?;
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .ok_or_else(control::invalid)
}

fn citation(access: &SearchAccess, candidate: &sag_protocol::types::Candidate) -> Result<Value> {
    if candidate.path.starts_with("sag-help/") {
        return Ok(
            json!({"name":candidate.title,"candidate":workspace::candidate(access,candidate)?}),
        );
    }
    let path = candidate.source_path.as_deref().unwrap_or(&candidate.path);
    let file = access.files.get(path).ok_or_else(control::stale)?;
    Ok(
        json!({"file_id":file.id,"name":file.name,"sha256":file.sha256,"revision":file.revision,"indexed_sha256":candidate.hash,
        "heading":candidate.heading,"content":candidate.content,"start_line":candidate.start_line,
        "end_line":candidate.end_line,"source_spans":candidate.source_spans,"table_row":candidate.table_row,
        "candidate":workspace::candidate(access, candidate)?}),
    )
}

fn search_citation(http: &Http, caller: &Scope, access: &SearchAccess, candidate: &sag_protocol::types::Candidate) -> Result<Value> {
    let mut result = citation(access, candidate)?;
    let path = candidate.source_path.as_deref().unwrap_or(&candidate.path);
    let file = access.files.get(path).ok_or_else(control::stale)?;
    let source = SourceRevision {
        shared:access.proof(&file.id), file_id: file.id.clone(), revision: file.revision, sha256: file.sha256.clone(),
        indexed_sha256: candidate.hash.clone(),
    };
    if !access.has_source(&source) { return Err(control::stale()); }
    // A local search-summary ticket must never become a second route for foreign text.
    if source.shared.is_some() {return Ok(result);}
    let entry = SummarySource {
        session: caller.session.digest.clone(), tenant: caller.tenant_id.clone(),
        scope_version: caller.session.scope_version, acl_version: caller.acl_version,
        candidate: candidate.clone(), source,
    };
    let ticket = http.summary_sources.lock().map_err(|_| control::stale())?.insert(entry);
    result["candidate"]["summary_ticket"] = json!(ticket);
    Ok(result)
}

fn named(access: &SearchAccess, entry: sag_protocol::types::Entry) -> Result<Value> {
    let id = if entry.directory {
        access.folders.get(&entry.path)
    } else {
        access.files.get(&entry.path).map(|record| &record.id)
    };
    Ok(
        json!({"name":entry.name,"directory":entry.directory,"resource_id":id.ok_or_else(control::stale)?}),
    )
}

async fn deep(
    source_store: Arc<crate::store::Store>,
    service: &Arc<crate::service::Service>,
    indexed: &[String],
    query: String,
    cancel: CancellationToken,
    authorize: &(dyn Fn() -> Result<()> + Send + Sync),
) -> Result<Vec<sag_protocol::types::Candidate>> {
    if indexed.is_empty() {
        return Ok(Vec::new());
    }
    let settings = service.store.settings()?;
    if settings.jev.model.is_empty()
        || (settings.jev.auth_mode != sag_protocol::types::ModelAuthMode::None
            && !crate::models::has_secret(&service.data_dir, "jev")?)
    {
        return Err(Rejected(409, "decision_not_configured", "请先配置租户检索模型").into());
    }
    let tools = crate::sag_mcp::SagTools {
            created_files: None,
        store: source_store,
        http: service.model_http(),
        data_dir: service.data_dir.clone(),
        settings,
        scope: indexed.to_vec(),
        references: Vec::new(),
        enabled: vec!["search".into()],
        cancel,
        progress: Arc::new(|_, _, _| {}),
    };
    tools.deep_search_authorized(&query, authorize).await
}

async fn guarded<T>(
    http: &Http,
    caller: &Scope,
    disconnected: &CancellationToken,
    cancel: &CancellationToken,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let mut clock = tokio::time::interval(Duration::from_millis(100));
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            _=disconnected.cancelled()=>{cancel.cancel();return Err(control::stale());}
            _=clock.tick()=>{
                if let Err(error)=http.control.read_scoped(caller,|_,_|Ok(())) {
                    cancel.cancel();
                    return Err(error);
                }
            }
            value=&mut work=>{
                http.control.read_scoped(caller,|_,_|Ok(()))?;
                return value;
            }
        }
    }
}

async fn search(
    http: &Arc<Http>,
    caller: &Scope,
    search: Search,
    disconnected: &CancellationToken,
) -> Result<HttpResponse> {
    if search.query.trim().is_empty() || search.query.chars().count() > 2000 {
        return Err(control::invalid());
    }
    let mixed = search.scope.iter().any(|id| SearchAccess::is_shared(id));
    let worker = http.clone();
    let scope = caller.clone();
    let wait = http.metrics.wait(&scope.tenant_id);
    let (service, mut access) = tokio::task::spawn_blocking(move || {
        drop(wait);
        if mixed {
            worker.library.browser_access(&worker.control, &scope)
        } else {
            worker.library.search_access(&worker.control, &scope)
        }
    })
    .await??;
    access.restrict(&search.scope)?;
    let page = search.page.unwrap_or(1).max(1);
    if !mixed {
        let result = search_one(
            http,
            caller,
            &search,
            disconnected,
            service.clone(),
            service,
            Arc::new(access),
            page,
        )
        .await?;
        return Ok(response(StatusCode::OK, result));
    }
    let mut parts = Vec::new();
    let mut local = access.clone();
    local.local_only();
    if !local.names.is_empty() {
        parts.push((service.clone(), Arc::new(local)));
    }
    for (tenant, docs) in access.by_store() {
        if tenant.is_empty() {
            continue;
        }
        let origin = access
            .store_for(&docs[0])
            .ok_or_else(control::stale)?
            .clone();
        let mut slice = access.clone();
        slice.only_ids(
            &docs
                .iter()
                .map(|p| access.files[&access.documents[p]].id.clone())
                .collect(),
        );
        parts.push((origin, Arc::new(slice)));
    }
    // Page through each existing ranking without scoring a second time.
    let mut total = 0usize;
    let mut size = 0usize;
    let mut groups = Vec::new();
    let mut hits = Vec::new();
    let mut elapsed = 0u64;
    if search.mode == "deep" {
        let settings = service.store.settings()?;
        SharedGuard {
            access: Arc::new(access.clone()),
            control: http.control.clone(),
            caller: caller.clone(),
            proxy: settings.model_proxy.clone(),
        }
        .permit(&settings.jev, true)?;
    }
    for (owner, scope) in parts {
        let mut first = search_one(
            http,
            caller,
            &search,
            disconnected,
            service.clone(),
            owner.clone(),
            scope.clone(),
            1,
        )
        .await?;
        if search.mode == "deep" {
            elapsed += first["elapsed_ms"].as_u64().unwrap_or(0);
            hits.append(first["hits"].as_array_mut().ok_or_else(control::stale)?);
        } else {
            let count = first["pagination"]["total"]
                .as_u64()
                .ok_or_else(control::stale)? as usize;
            size = first["pagination"]["page_size"]
                .as_u64()
                .ok_or_else(control::stale)? as usize;
            groups.push((total, count, owner, scope, first));
            total += count;
        }
    }
    let terms = crate::text::search_terms(&search.query);
    let mut result = json!({"terms":terms});
    if search.mode == "deep" {
        result["elapsed_ms"] = json!(elapsed);
    } else {
        if size == 0 {
            return Err(control::missing());
        }
        let page = page.min(total.div_ceil(size).max(1));
        let start = (page - 1) * size;
        for (base, count, owner, scope, first) in groups {
            let lo = start.saturating_sub(base);
            let hi = (start + size).saturating_sub(base).min(count);
            if lo >= hi {
                continue;
            }
            for idx in lo / size..=(hi - 1) / size {
                let part = if idx == 0 {
                    first.clone()
                } else {
                    search_one(
                        http,
                        caller,
                        &search,
                        disconnected,
                        service.clone(),
                        owner.clone(),
                        scope.clone(),
                        idx + 1,
                    )
                    .await?
                };
                let rows = part["hits"].as_array().ok_or_else(control::stale)?;
                hits.extend(
                    rows.iter()
                        .take(hi - idx * size)
                        .skip(lo.saturating_sub(idx * size))
                        .cloned(),
                );
            }
        }
        result["pagination"] = json!({"page":page,"total":total,"page_size":size});
    }
    access.verify_bytes()?;
    access.check(&http.control, caller)?;
    result["hits"] = Value::Array(hits);
    Ok(response(StatusCode::OK, result))
}

async fn search_one(
    http: &Arc<Http>,
    caller: &Scope,
    search: &Search,
    disconnected: &CancellationToken,
    service: Arc<crate::service::Service>,
    source: Arc<crate::service::Service>,
    access: Arc<SearchAccess>,
    page: usize,
) -> Result<Value> {
    let started = std::time::Instant::now();
    let cancel = CancellationToken::new();
    let _on_drop = cancel.clone().drop_guard();
    let result = guarded(http, caller, disconnected, &cancel, async {
        // A page can require 20 source reads, digest checks and a large JSON
        // response. Keep those off the runtime that drives sockets and revocation.
        if search.mode == "quick" {
            let worker = http.clone();
            let access = access.clone();
            let query = search.query.clone();
            let scope = caller.clone();
            let stop = cancel.clone();
            let wait = http.metrics.wait(&scope.tenant_id);
            return tokio::task::spawn_blocking(move || {
                drop(wait);
                if stop.is_cancelled() {
                    return Err(control::stale());
                }
                use sag_protocol::types::QuickSearchHit;
                let versions = access
                    .documents
                    .iter()
                    .map(|(document, original)| {
                        let file = access.files.get(original).ok_or_else(control::stale)?;
                        let digest = access
                            .document_hashes
                            .get(&file.id)
                            .ok_or_else(control::stale)?;
                        Ok((original.as_str(), document.as_str(), digest.as_str()))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let page = source.store.quick_page_with_access(
                    &query,
                    &[],
                    page,
                    &stop,
                    Some((&access.names, &versions)),
                )?;
                let hits = page
                    .hits
                    .into_iter()
                    .map(|hit| match hit {
                        QuickSearchHit::Entry(entry) => named(&access, entry),
                        QuickSearchHit::Candidate(candidate) => {
                            search_citation(&worker, &scope, &access, &candidate)
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(json!({"hits":hits,"pagination":page.pagination,"terms":page.terms}))
            })
            .await?;
        }
        let terms = crate::text::search_terms(&search.query);
        let value = match search.mode.as_str() {
            "name" => {
                let page = source.store.search_name_page(
                    &search.query,
                    &[],
                    page,
                    &cancel,
                    Some(&access.names),
                )?;
                let hits = page
                    .entries
                    .into_iter()
                    .map(|entry| named(&access, entry))
                    .collect::<Result<Vec<_>>>()?;
                json!({"hits":hits,"pagination":page.pagination,"terms":terms})
            }
            "deep" => {
                let settings = service.store.settings()?;
                let gate = SharedGuard {
                    access: access.clone(),
                    control: http.control.clone(),
                    caller: caller.clone(),
                    proxy: settings.model_proxy.clone(),
                };
                gate.permit(&settings.jev, true)?;
                let authorize = || gate.check();
                let candidates = gate
                    .run(deep(
                        source.store.clone(),
                        &service,
                        &access.indexed,
                        search.query.clone(),
                        cancel.clone(),
                        &authorize,
                    ))
                    .await?;
                let hits = candidates
                    .iter()
                    .map(|candidate| search_citation(http, caller, &access, candidate))
                    .collect::<Result<Vec<_>>>()?;
                json!({"hits":hits,"terms":terms,"elapsed_ms":started.elapsed().as_millis() as u64})
            }
            _ => return Err(control::invalid()),
        };
        Ok(value)
    })
    .await;
    cancel.cancel();
    result
}

fn public_turn(access: &SearchAccess, turn: &sag_protocol::types::Message) -> Result<Value> {
    Ok(
        json!({"question":turn.question,"answer":turn.answer,"model":turn.model,
        "images":turn.images.iter().map(|photo|json!({"id":photo.id,"name":photo.name})).collect::<Vec<_>>(),
        "citations":turn.evidence.iter().map(|source|citation(access,source)).collect::<Result<Vec<_>>>()?}),
    )
}

async fn answer(
    http: &Arc<Http>,
    caller: &Scope,
    input: Ask,
    disconnect: &CancellationToken,
    request_id: &str,
    cancel: &CancellationToken,
    events: &mpsc::Sender<Value>,
    frame_guard: &Mutex<Option<SharedGuard>>,
) -> Result<Value> {
    use crate::agent::{self, AgentOptions, AnswerDelta};
    use sag_protocol::types::Message;
    let question = input.question.trim();
    if question.is_empty() && input.images.is_empty() || question.chars().count() > 2000 {
        return Err(control::invalid());
    }
    if input.help
        && (!input.scope.is_empty() || !input.references.is_empty() || !input.images.is_empty())
    {
        return Err(control::invalid());
    }
    let tenant_lock = http.tenant_history_lock(caller)?;
    let wait = http.metrics.wait(&caller.tenant_id);
    let _tenant_access = tenant_lock.read().await;
    drop(wait);
    // Enumerating authorized documents does filesystem and SQLite work. Leave
    // the HTTP runtime available to stream answers and notice disconnections.
    let worker = http.clone();
    let scope = caller.clone();
    let wait = http.metrics.wait(&scope.tenant_id);
    let shared_request = input
        .scope
        .iter()
        .chain(&input.references)
        .any(|id| SearchAccess::is_shared(id));
    let include_shared = shared_request || input.conversation_id.is_some();
    let (service, visible) = tokio::task::spawn_blocking(move || {
        drop(wait);
        if include_shared {
            worker.library.browser_access(&worker.control, &scope)
        } else {
            worker.library.search_access(&worker.control, &scope)
        }
    })
    .await??;
    if cancel.is_cancelled() || disconnect.is_cancelled() {
        return Err(control::stale());
    }
    let history_lock = http.history_lock(caller)?;
    let wait = http.metrics.wait(&caller.tenant_id);
    let _history_access = history_lock.read().await;
    drop(wait);
    let mut access = visible.clone();
    // References alone can select shared files, but never widen a local-only request.
    if input.scope.is_empty() && shared_request {
        let ids = input
            .references
            .iter()
            .filter(|id| SearchAccess::is_shared(id))
            .cloned()
            .collect();
        let mut selected = visible.clone();
        selected.only_ids(&ids);
        access.local_only();
        access.extend_shared(selected);
    } else {
        access.restrict(&input.scope)?;
    }
    let references: Vec<_> = input
        .references
        .iter()
        .map(|id| {
            access
                .documents
                .iter()
                .find(|(_, original)| {
                    access
                        .files
                        .get(*original)
                        .is_some_and(|file| &file.id == id)
                })
                .map(|(path, _)| path.clone())
                .ok_or_else(control::missing)
        })
        .collect::<Result<_>>()?;
    let mut chat = if let Some(id) = input.conversation_id.as_ref() {
        http.library
            .chat(&http.control, caller, &service, &visible, id)?
    } else {
        StoredChat::new(if question.is_empty() {
            "照片提问"
        } else {
            question
        })
    };
    if chat
        .conversation
        .messages
        .iter()
        .any(|message| message.help != input.help)
    {
        return Err(control::invalid());
    }
    let mut settings = service.store.settings()?;
    if let Some(model) = input.model {
        if model != settings.answer.model && !settings.answer.models.contains(&model) {
            return Err(control::invalid());
        }
        settings.answer.model = model;
    }
    if input.reasoning_effort.is_some() {
        settings.answer.reasoning_effort = input.reasoning_effort;
    }
    let image_ids = if let Some(index) = input.replace_from {
        chat.conversation
            .messages
            .get(index)
            .ok_or_else(control::missing)?
            .images
            .iter()
            .map(|image| image.id.clone())
            .collect()
    } else {
        input.images
    };
    let resolved = if image_ids.is_empty() {
        Vec::new()
    } else {
        let directory = http
            .library
            .member_photos(&http.control, caller, &service)?;
        for photo in &image_ids {
            http.library
                .check_photo(&http.control, caller, &service, photo, Some(&chat))?;
        }
        crate::chat_image::resolve(&directory, &image_ids, &settings.runtime, &|| {
            cancel.is_cancelled()
        })
        .map_err(|_| Rejected(400, "attachment_unavailable", "照片附件不可用，请重新选择"))?
    };
    let undo = input.replace_from.map(|_| chat.clone());
    if let Some(index) = input.replace_from {
        chat.conversation.messages.truncate(index);
        chat.sources.truncate(index);
    }
    let mut message = Message {
        help: input.help,
        created_at: Some(crate::store::now()),
        question: question.into(),
        answer: String::new(),
        images: resolved.iter().map(|image| image.meta.clone()).collect(),
        image_data: resolved.into_iter().map(|image| image.data_url).collect(),
        reasoning: String::new(),
        reasoning_blocks: Vec::new(),
        evidence: Vec::new(),
        model: settings.answer.model.clone(),
        scope: input.scope,
        references: input.references,
        status: "running".into(),
        error: None,
        retrieval_question: question.into(),
        tool_calls: Vec::new(),
        context: None,
        note_path: None,
    };
    let used = visible.history_scope(&chat.sources, Some(&access));
    let gate = SharedGuard {
        control: http.control.clone(),
        caller: caller.clone(),
        access: Arc::new(used),
        proxy: settings.model_proxy.clone(),
    };
    if !gate.access.shared.is_empty() {
        gate.permit(&settings.answer, false)?;
        *frame_guard.lock().map_err(|_| control::stale())? = Some(gate.clone());
    }
    let authorize = || gate.check();
    let notify = |stage: &str,
                  delta: Option<AnswerDelta<'_>>,
                  count: usize,
                  tool: Option<(&sag_protocol::types::ToolCallRecord, bool)>| {
        if cancel.is_cancelled() || authorize().is_err() {
            cancel.cancel();
            return;
        }
        let mut value = match delta {
            Some(AnswerDelta::Append(text)) => json!({"type":"append","text":text}),
            Some(AnswerDelta::Replace(text)) => json!({"type":"replace","text":text}),
            Some(AnswerDelta::Reasoning(text, block)) => {
                json!({"type":"reasoning","text":text,"block":block})
            }
            _ => json!({"type":"status","text":stage}),
        };
        value["stage"] = json!(stage);
        value["count"] = json!(count);
        if let Some((call, finished)) = tool {
            let mut call = call.clone();
            call.result = None;
            call.error = call.error.as_ref().map(|_| "工具执行未完成".into());
            value["tool"] = json!({"call":call,"finished":finished});
        }
        let _ = events.try_send(value);
    };
    if input.help {
        guarded(
            http,
            caller,
            disconnect,
            cancel,
            crate::help::answer_for_product(
                &service,
                &settings,
                &mut message,
                &chat.conversation.messages,
                cancel,
                Some(&authorize),
                notify,
            ),
        )
        .await?;
        if cancel.is_cancelled() || disconnect.is_cancelled() {
            return Err(control::stale());
        }
        return save_answer(
            http,
            caller,
            &service,
            &visible,
            chat,
            message,
            Vec::new(),
            request_id,
            undo,
        );
    }
    if access.indexed.is_empty() && (image_ids.is_empty() || access.names.is_empty()) {
        message.answer = "当前没有可用于问答的已索引资料。".into();
        return save_answer(
            http,
            caller,
            &service,
            &visible,
            chat,
            message,
            Vec::new(),
            request_id,
            undo,
        );
    }
    if settings.answer.model.is_empty()
        || (settings.answer.auth_mode != sag_protocol::types::ModelAuthMode::None
            && !crate::models::has_secret(&service.data_dir, "answer")?)
    {
        return Err(Rejected(409, "answer_not_configured", "请先配置租户问答模型").into());
    }
    let key = if settings.answer.auth_mode == sag_protocol::types::ModelAuthMode::None {
        String::new()
    } else {
        crate::models::secret(&service.data_dir, "answer")?
    };
    let client = service.model_http().client(&settings.model_proxy)?;
    let profile = settings
        .model_profiles
        .get(&settings.answer.model)
        .cloned()
        .unwrap_or_default();
    let enabled = if profile.sag2_enabled {
        profile
            .mcp_tools
            .get(crate::sag_mcp::ID)
            .cloned()
            .unwrap_or_else(|| {
                crate::sag_mcp::NAMES
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect()
            })
    } else {
        Vec::new()
    };
    let access = Arc::new(access);
    let tools = crate::enterprise::tools::TenantTools::new(
        crate::sag_mcp::SagTools {
            created_files: None,
            store: service.store.clone(),
            http: service.model_http(),
            data_dir: service.data_dir.clone(),
            settings: settings.clone(),
            scope: access.indexed.clone(),
            references,
            enabled,
            cancel: cancel.clone(),
            progress: Arc::new(|_, _, _| {}),
        },
        http.control.clone(),
        caller.clone(),
        access.clone(),
    );
    let mut mcp = crate::mcp::McpSession::open_with_proxy(
        Vec::new(),
        &client,
        &settings.model_proxy,
        settings.timeout_secs,
        cancel,
        &profile.mcp_tools,
    )
    .await?;
    mcp.attach_tenant_tools(tools.clone());
    let started = std::time::Instant::now();
    guarded(
        http,
        caller,
        disconnect,
        cancel,
        gate.run(agent::answer(
            &client,
            &settings.answer,
            &key,
            &mut message,
            &chat.conversation.messages,
            settings.answer_context_tokens,
            settings
                .answer_output_tokens
                .min(settings.answer_context_tokens / 4),
            settings.timeout_secs,
            cancel,
            AgentOptions {
                steering: None, spill_dir: None,
                runtime: Some(&settings.runtime),
                max_tool_calls: settings.max_tool_calls,
                sag2_enabled: false,
                system_prompt: &profile.system_prompt,
                mcp: Some(&mcp),
                before_model: Some(&authorize),
            },
            |_| async { anyhow::bail!("企业检索通过授权工具调用") },
            |_, _| async { Ok(false) },
            notify,
        )),
    )
    .await?;
    if let Some(context) = &mut message.context {
        context.elapsed_ms = Some(started.elapsed().as_millis() as u64);
    }
    // Model tool responses never receive server image paths. Re-attach figures
    // afterwards using the authorized indexed document for each source.
    for candidate in &mut message.evidence {
        if !access.shared.is_empty() && candidate.source_path.is_none() {
            let file = access
                .files
                .values()
                .find(|f| f.id == candidate.path)
                .ok_or_else(control::stale)?;
            candidate.source_path = Some(crate::store::path_text(&file.path)?);
            if access.shared.contains_key(&candidate.path) {
                candidate.figures.clear();
                continue;
            }
        }
        let original = candidate.source_path.as_deref().unwrap_or(&candidate.path);
        if let Some((document, _)) = access
            .documents
            .iter()
            .find(|(_, source)| source.as_str() == original)
        {
            let mut indexed = candidate.clone();
            indexed.path = document.clone();
            service.store.attach_figures(&mut indexed);
            candidate.figures = indexed.figures;
        } else {
            candidate.figures.clear();
        }
    }
    let mut dependencies: Vec<_> = chat.sources.iter().flatten().cloned().collect();
    dependencies.extend(tools.sources()?);
    // The agent may use a document without citing it. A shared scope also carries
    // its file identities in the request, so bind these to the saved turn.
    for file in access
        .files
        .values()
        .filter(|f| access.shared.contains_key(&f.id))
    {
        dependencies.push(SourceRevision {
            file_id: file.id.clone(),
            revision: file.revision,
            sha256: file.sha256.clone(),
            indexed_sha256: access.document_hashes[&file.id].clone(),
            shared: access.proof(&file.id),
        });
    }
    for candidate in &message.evidence {
        let path = candidate.source_path.as_deref().unwrap_or(&candidate.path);
        let source = access.files.get(path).ok_or_else(control::stale)?;
        dependencies.push(SourceRevision {
            shared: access.proof(&source.id),
            file_id: source.id.clone(),
            revision: source.revision,
            sha256: source.sha256.clone(),
            indexed_sha256: candidate.hash.clone(),
        });
    }
    dependencies.sort_by(|a, b| (&a.file_id, a.revision).cmp(&(&b.file_id, b.revision)));
    dependencies.dedup();
    if cancel.is_cancelled() || disconnect.is_cancelled() {
        return Err(control::stale());
    }
    save_answer(
        http,
        caller,
        &service,
        &visible,
        chat,
        message,
        dependencies,
        request_id,
        undo,
    )
}

fn save_answer(
    http: &Http,
    caller: &Scope,
    service: &crate::service::Service,
    access: &SearchAccess,
    mut chat: StoredChat,
    mut message: sag_protocol::types::Message,
    dependencies: Vec<SourceRevision>,
    request_id: &str,
    undo: Option<StoredChat>,
) -> Result<Value> {
    message.status = "complete".into();
    let turn = public_turn(access, &message)?;
    chat.conversation.messages.push(message);
    chat.conversation.updated = crate::store::now();
    chat.sources.push(dependencies);
    http.library
        .save_chat(&http.control, caller, service, access, &chat, request_id)?;
    let undo = undo.map(|prior| workspace::remember_chat(http, caller, prior));
    Ok(
        json!({"conversation_id":chat.conversation.id,"request_id":request_id,"turn":turn,"undo":undo,
        "conversation":workspace::conversation(access,&chat)?}),
    )
}

fn launch_answer(
    http: Arc<Http>,
    caller: Scope,
    input: Ask,
    disconnect: CancellationToken,
    request_id: String,
) -> HttpResponse {
    let (tx, rx) = mpsc::channel(32);
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();
    let check_id = request_id.clone();
    let state = http.clone();
    let scope = caller.clone();
    let frame_guard=Arc::new(Mutex::new(None));
    let task_guard=frame_guard.clone();
    tokio::spawn(async move {
        let result = answer(
            &state,
            &scope,
            input,
            &disconnect,
            &check_id,
            &task_cancel,
            &tx,
            &task_guard,
        )
        .await;
        if !task_cancel.is_cancelled() {
            let event = match result {
                Ok(value) => json!({"type":"complete","value":value}),
                Err(error) => {
                    let error = api_error(error);
                    json!({"type":"error","message":error.message,"code":error.code,"request_id":check_id})
                }
            };
            let _ = tx.send(event).await;
        }
    });
    let frames = futures_util::stream::unfold(
        (rx, http, caller, cancel.clone().drop_guard(), frame_guard),
        |(mut rx, http, scope, guard, frame_guard)| async move {
            let value = rx.recv().await?;
            if http.control.read_scoped(&scope, |_, _| Ok(())).is_err() {
                return None;
            }
            if let Some(active)=frame_guard.lock().ok()?.as_ref(){
                active.check().ok()?;
            }
            let bytes = Bytes::from(format!("{value}\n"));
            Some((
                Ok::<_, std::convert::Infallible>(Frame::data(bytes)),
                (rx, http, scope, guard, frame_guard),
            ))
        },
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-request-id", request_id)
        .body(StreamBody::new(frames).boxed())
        .expect("answer stream response")
}

async fn summarize(
    http: &Arc<Http>,
    caller: &Scope,
    input: SummaryRequest,
    disconnect: &CancellationToken,
    cancel: &CancellationToken,
    events: &mpsc::Sender<Value>,
) -> Result<Value> {
    if input.question.trim().is_empty() || input.question.chars().count() > 2000 || input.tickets.is_empty() {
        return Err(control::invalid());
    }
    let worker = http.clone();
    let scope = caller.clone();
    let tickets = input.tickets;
    let stop = cancel.clone();
    let (service, access, settings, sources) = guarded(http, caller, disconnect, cancel, async {
        tokio::task::spawn_blocking(move || {
            let (service, access) = worker.library.search_access(&worker.control, &scope)?;
            let settings = service.store.settings()?;
            if !settings.search_summary_enabled {
                return Err(Rejected(409, "summary_disabled", "自动总结已关闭").into());
            }
            let sources = {
                let saved = worker.summary_sources.lock().map_err(|_| control::stale())?;
                tickets.iter().take(settings.search_summary_sources).map(|ticket| {
                    let entry = saved.get(ticket).ok_or_else(control::stale)?;
                    if entry.session != scope.session.digest || entry.tenant != scope.tenant_id
                        || entry.scope_version != scope.session.scope_version || entry.acl_version != scope.acl_version
                    {
                        return Err(control::stale());
                    }
                    Ok(entry.clone())
                }).collect::<Result<Vec<_>>>()?
            };
            // File checksums must not hold the cross-tenant ticket lock.
            for entry in &sources {
                if stop.is_cancelled() || !access.has_source(&entry.source) {
                    return Err(control::stale());
                }
            }
            Ok((service, access, settings, sources))
        }).await?
    }).await?;
    let candidates = sources.iter().map(|entry| entry.candidate.clone()).collect::<Vec<_>>();
    let mut config = settings.answer.clone();
    if !settings.search_summary_model.is_empty() { config.model.clone_from(&settings.search_summary_model); }
    config.reasoning_effort = settings.model_profiles.get(&config.model).and_then(|profile| profile.reasoning_effort);
    if input.reasoning_effort.is_some() { config.reasoning_effort = input.reasoning_effort; }
    let key = if config.auth_mode == sag_protocol::types::ModelAuthMode::None {
        String::new()
    } else {
        crate::models::secret(&service.data_dir, "answer")?
    };
    let plan = crate::models::prepare_search_summary(&config, &input.question, &candidates,
        settings.answer_context_tokens, settings.answer_output_tokens.min(settings.answer_context_tokens / 4))?;
    let client = service.model_http().client(&settings.model_proxy)?;
    http.control.read_scoped(caller, |_, _| Ok(()))?;
    let result = guarded(http, caller, disconnect, cancel,
        crate::models::answer_with_runtime(&client, &config, &key, &plan, settings.timeout_secs,
            &settings.runtime, cancel, |delta| {
                if cancel.is_cancelled() || http.control.read_scoped(caller, |_, _| Ok(())).is_err() {
                    cancel.cancel();
                    return;
                }
                let _ = events.try_send(json!({"type":"append","text":delta}));
            })).await?;
    let access = guarded(http, caller, disconnect, cancel, async {
        tokio::task::spawn_blocking(move || {
            if sources.iter().any(|entry| !access.has_source(&entry.source)) {
                return Err(control::stale());
            }
            Ok(access)
        }).await?
    }).await?;
    let evidence = plan.evidence.iter().map(|candidate| workspace::candidate(&access, candidate)).collect::<Result<Vec<_>>>()?;
    let mut context = plan.context;
    context.input_tokens = result.input_tokens;
    context.output_tokens = result.output_tokens;
    Ok(json!({"text":result.text,"evidence":evidence,"context":context}))
}

fn launch_summary(http: Arc<Http>, caller: Scope, input: SummaryRequest,
    disconnect: CancellationToken, request_id: String) -> HttpResponse {
    let (tx, rx) = mpsc::channel(32);
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();
    let state = http.clone();
    let scope = caller.clone();
    tokio::spawn(async move {
        let result = summarize(&state, &scope, input, &disconnect, &task_cancel, &tx).await;
        if !task_cancel.is_cancelled() {
            let event = match result {
                Ok(value) => json!({"type":"complete","value":value}),
                Err(error) => {
                    let error = api_error(error);
                    json!({"type":"error","message":error.message,"code":error.code})
                }
            };
            let _ = tx.send(event).await;
        }
    });
    let frames = futures_util::stream::unfold((rx, http, caller, cancel.drop_guard()),
        |(mut rx, http, scope, guard)| async move {
            let value = rx.recv().await?;
            if http.control.read_scoped(&scope, |_, _| Ok(())).is_err() { return None; }
            Some((Ok::<_, std::convert::Infallible>(Frame::data(Bytes::from(format!("{value}\n")))),
                (rx, http, scope, guard)))
        });
    Response::builder().header(header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store").header("x-request-id", request_id)
        .body(StreamBody::new(frames).boxed()).expect("summary stream response")
}

async fn library_route(
    http: Arc<Http>,
    request: Request<Incoming>,
    session: &Session,
    request_id: &str,
    disconnected: CancellationToken,
) -> Result<HttpResponse> {
    let tenant = request
        .headers()
        .get("x-sag-tenant")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(control::stale)?;
    let version = request
        .headers()
        .get("x-sag-scope")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .ok_or_else(control::stale)?;
    let caller = http.control.scope(session, tenant, version)?;
    events::identify(request_id,Some(&caller.tenant_id),"member",&caller.member_id,false);
    let permit = if admission::metered(request.uri().path()) {
        Some(http.admission.enter(&caller.tenant_id, request_id)?)
    } else {
        None
    };
    let response = dispatch_library(http, request, caller, request_id, disconnected).await?;
    Ok(match permit {
        Some(permit) => permit.hold(response),
        None => response,
    })
}

async fn dispatch_library(
    http: Arc<Http>,
    mut request: Request<Incoming>,
    caller: Scope,
    request_id: &str,
    disconnected: CancellationToken,
) -> Result<HttpResponse> {
    let path = request.uri().path().to_owned();
    let value = match (request.method().clone(), path.as_str()) {
        (Method::POST, "/enterprise/jobs/resume") => {
            let input = body::<control::jobs::Resume>(request).await?;
            let http=http.clone();
            let id=request_id.to_owned();
            tokio::task::spawn_blocking(move||http.library.resume_job(&http.control,&caller,input,&id)).await??
        }
        (Method::GET, "/enterprise/folders") => {
            json!(http.library.folders(&http.control, &caller)?)
        }
        (Method::GET, "/enterprise/folders/removed") => {
            json!(http.library.removed_folders(&http.control, &caller)?)
        }
        (Method::GET, "/enterprise/workspace") => {
            let http = http.clone();
            tokio::task::spawn_blocking(move || workspace::snapshot(&http, &caller)).await??
        }
        (Method::POST, "/enterprise/roots/remove-all") => {
            let http = http.clone();
            let id = request_id.to_owned();
            tokio::task::spawn_blocking(move || http.library.remove_all_roots(&http.control, &caller, &id)).await??;
            Value::Null
        }
        (Method::POST, "/enterprise/data/clear") => {
            if !http.library.can_configure(&http.control, &caller)? { return Err(control::denied()); }
            let tenant_lock = http.tenant_history_lock(&caller)?;
            let _exclusive = tenant_lock.try_write().map_err(|_| Rejected(409, "conversation_busy", "请先停止当前知识库中正在进行的问答，再清除所有数据"))?;
            let http = http.clone();
            let id = request_id.to_owned();
            tokio::task::spawn_blocking(move || http.library.clear_tenant_data(&http.control, &caller, &id)).await??;
            Value::Null
        }
        (Method::GET, "/enterprise/workspace/info") => {
            http.control.read_scoped(&caller, |_, _| Ok(()))?;
            json!({"version":sag_protocol::BUILD_VERSION, "data_directory":"web-library"})
        }
        (Method::POST, "/enterprise/cli/execute") => {
            let input = body_with_limit(request, sag_protocol::MAX_REQUEST as usize).await?;
            cli::execute(&http, &caller, input, request_id, &disconnected).await?
        }
        (Method::GET, "/enterprise/api/keys") => http.library.list_keys(&http.control,&caller)?,
        (Method::POST, "/enterprise/api/keys/create") => {
            let input: KeyCreate = body_with_limit(request, KEY_SCOPE_BODY_LIMIT).await?;
            http.library.create_key(&http.control,&caller,input,request_id)?
        }
        (Method::POST, "/enterprise/api/keys/update") => {
            let input: KeyUpdate = body_with_limit(request, KEY_SCOPE_BODY_LIMIT).await?;
            http.library.update_key(&http.control,&caller,input,request_id)?;
            Value::Null
        }
        (Method::POST, "/enterprise/api/keys/revoke") => {
            let input: KeyRevoke = body(request).await?;
            http.library.revoke_key(&http.control,&caller,input,request_id)?;
            Value::Null
        }
        (Method::POST, "/enterprise/settings/save") => {
            let input = body(request).await?;
            let http = http.clone();
            let id = request_id.to_owned();
            tokio::task::spawn_blocking(move || settings::save(&http, &caller, input, &id)).await??
        }
        (Method::POST, "/enterprise/settings/preferences") => {
            settings::save_preferences(&http, &caller, body(request).await?, request_id)?
        }
        (Method::POST, "/enterprise/settings/operation") => {
            let input = body(request).await?;
            settings::operation(&http, &caller, input, request_id, &disconnected).await?
        }
        (Method::POST, "/enterprise/online") => {
            let action = body::<sag_protocol::online_import::Action>(request).await?;
            online::operation(&http, &caller, action, request_id, &disconnected).await?
        }
        (Method::POST, "/enterprise/artifacts") => {
            let action = body::<sag_protocol::agent_artifacts::Action>(request).await?;
            artifact::operation(&http,&caller,action,request_id,&disconnected).await?
        }
        (Method::GET, "/enterprise/events") => {
            return workspace::events(http, caller, disconnected);
        }
        (Method::GET, "/enterprise/help/document") => {
            let document =
                crate::help::document(&query(&request, "path")?).map_err(|_| control::missing())?;
            http.control.read_scoped(&caller, |_, _| Ok(()))?;
            json!(document)
        }
        (Method::GET, "/enterprise/index/history") => {
            workspace::index_history(&http, &caller, None)?
        }
        (Method::GET, "/enterprise/index/log") => {
            let id = query(&request, "id")?
                .parse()
                .map_err(|_| control::invalid())?;
            workspace::index_history(&http, &caller, Some(id))?
        }
        (Method::POST, "/enterprise/search") => {
            return search(&http, &caller, body(request).await?, &disconnected).await;
        }
        (Method::POST, "/enterprise/summary") => {
            let input = body(request).await?;
            return Ok(launch_summary(http, caller, input, disconnected, request_id.to_owned()));
        }
        (Method::POST, "/enterprise/file/fold") => {
            let input = body(request).await?;
            return Ok(fold::launch(http, caller, input, disconnected, request_id.to_owned()));
        }
        (Method::GET, "/enterprise/notes") => json!(notes::list(&http, &caller)?),
        (Method::GET, "/enterprise/note") => json!(notes::get(&http, &caller, &query(&request, "file_id")?)?),
        (Method::POST, "/enterprise/notes/verify") => json!(notes::verify(&http, &caller, body(request).await?)?),
        (Method::POST, "/enterprise/note/save") => {
            let input = body(request).await?;
            let http = http.clone();
            let id = request_id.to_owned();
            json!(tokio::task::spawn_blocking(move || notes::save(&http, &caller, input, &id)).await??)
        }
        (Method::POST, "/enterprise/explore/overview") => {
            explore::overview(&http, &caller, body(request).await?, &disconnected).await?
        }
        (Method::POST, "/enterprise/explore/graph") => {
            explore::graph(&http, &caller, body(request).await?, &disconnected).await?
        }
        (Method::POST, "/enterprise/explore/evidence") => {
            explore::evidence(&http, &caller, body(request).await?, &disconnected).await?
        }
        (Method::POST, "/enterprise/ask") => {
            let input = body(request).await?;
            return Ok(launch_answer(
                http,
                caller,
                input,
                disconnected,
                request_id.to_owned(),
            ));
        }
        (Method::GET, "/enterprise/chats") => json!(http.library.chats(&http.control, &caller)?),
        (Method::GET, "/enterprise/conversations") => workspace::chats(&http, &caller)?,
        (Method::POST, "/enterprise/conversations/clear") => {
            workspace::clear_chats(&http, &caller, request_id).await?
        }
        (Method::POST, "/enterprise/conversation/edit") => {
            workspace::edit_chat(&http, &caller, body(request).await?, request_id)?
        }
        (Method::POST, "/enterprise/conversation/undo") => {
            workspace::undo_chat(&http, &caller, body(request).await?, request_id)?
        }
        (Method::GET, "/enterprise/editor/drafts") => {
            workspace::editor_drafts(&http, &caller, None)?
        }
        (Method::POST, "/enterprise/editor/draft") => {
            workspace::editor_drafts(&http, &caller, Some(body(request).await?))?
        }
        (Method::GET, "/enterprise/draft") => {
            json!(http.library.draft(&http.control, &caller, None)?)
        }
        (Method::POST, "/enterprise/draft") => {
            let draft: QuestionDraft = body(request).await?;
            json!(http.library.draft(&http.control, &caller, Some(draft))?)
        }
        (Method::POST, "/enterprise/attachment") => {
            let name = query(&request, "name")?;
            let service = http.library.service(&http.control, &caller)?;
            let directory = http
                .library
                .member_photos(&http.control, &caller, &service)?;
            let bytes = tokio::time::timeout(
                Duration::from_secs(30),
                Limited::new(request.into_body(), sag_protocol::photo::MAX_BYTES).collect(),
            )
            .await
            .map_err(|_| control::invalid())?
            .map_err(|_| control::invalid())?
            .to_bytes();
            let extension = crate::chat_image::detect_extension(&bytes).ok_or(Rejected(
                400,
                "invalid_photo",
                "不支持的聊天图片格式",
            ))?;
            if disconnected.is_cancelled() {
                return Err(control::stale());
            }
            let photo = tokio::task::spawn_blocking(move || {
                http.control.write_scoped(&caller, |_, _| {
                    let generation =
                        sag_protocol::photo::AttachmentGeneration::capture(&directory)?;
                    crate::chat_image::store_upload(
                        &directory, &name, extension, &bytes, generation,
                    )
                    .map_err(|_| Rejected(400, "invalid_photo", "照片格式或尺寸不受支持").into())
                })
            })
            .await??;
            json!({"id":photo.id,"name":photo.name,"width":photo.width,"height":photo.height})
        }
        (Method::POST, "/enterprise/attachment/discard") => {
            let input: DiscardPhotos = body(request).await?;
            let service = http.library.service(&http.control, &caller)?;
            let directory = http
                .library
                .member_photos(&http.control, &caller, &service)?;
            let draft = http.library.draft(&http.control, &caller, None)?;
            let mut unused = Vec::new();
            for id in input.ids {
                if !draft.images.contains(&id)
                    && http
                        .library
                        .check_photo(&http.control, &caller, &service, &id, None)
                        .is_ok()
                {
                    unused.push(id);
                }
            }
            http.control.write_scoped(&caller, |_, _| {
                crate::chat_image::discard(&directory, &unused)
            })?;
            Value::Null
        }
        (Method::GET, "/enterprise/figure") => {
            let file_id = query(&request, "file_id")?;
            let image_id = query(&request, "image_id")?;
            let revision: i64 = query(&request, "revision")?.parse().map_err(|_| control::invalid())?;
            let (service, access) = http.library.search_access(&http.control, &caller)?;
            let file = access.files.values().find(|file| file.id == file_id && file.revision == revision)
                .ok_or_else(control::missing)?;
            let source = SourceRevision { shared:None, file_id: file.id.clone(), revision: file.revision,
                sha256: file.sha256.clone(), indexed_sha256: access.document_hashes.get(&file.id).ok_or_else(control::missing)?.clone() };
            if !access.has_source(&source) { return Err(control::missing()); }
            let asset = access.figure_asset(&file_id, revision, &image_id).ok_or_else(control::missing)?;
            let worker = service.clone();
            let to_read = asset.path.clone();
            let cancel = disconnected.clone();
            let data = tokio::task::spawn_blocking(move || crate::service::load_image(to_read.to_string_lossy().into_owned(), &worker, &cancel))
                .await?.map_err(|_| control::missing())?;
            let (_, latest) = http.library.search_access(&http.control, &caller)?;
            if !latest.has_source(&source) || latest.figure_asset(&file_id, revision, &image_id).as_ref() != Some(&asset) {
                return Err(control::missing());
            }
            http.control.read_scoped(&caller, |_, _| Ok(()))?;
            json!({"data_url":data})
        }
        (Method::GET, "/enterprise/attachment") => {
            let id = query(&request, "image_id")?;
            let service = http.library.service(&http.control, &caller)?;
            let chat = if let Ok(conversation) = query(&request, "conversation_id") {
                let (_, access) = http.library.search_access(&http.control, &caller)?;
                Some(
                    http.library
                        .chat(&http.control, &caller, &service, &access, &conversation)?,
                )
            } else {
                None
            };
            http.library
                .check_photo(&http.control, &caller, &service, &id, chat.as_ref())?;
            let directory = http
                .library
                .member_photos(&http.control, &caller, &service)?;
            let runtime = service.store.settings()?.runtime;
            let mut result = tokio::task::spawn_blocking(move || {
                crate::chat_image::resolve(&directory, &[id], &runtime, &|| {
                    disconnected.is_cancelled()
                })
            })
            .await?
            .map_err(|_| control::missing())?;
            http.control.read_scoped(&caller, |_, _| Ok(()))?;
            let photo = result.pop().ok_or_else(control::missing)?;
            json!({"id":photo.meta.id,"name":photo.meta.name,"data_url":photo.data_url})
        }
        (Method::GET, "/enterprise/chat") => {
            let id = query(&request, "conversation_id")?;
            let (service, access) = http.library.browser_access(&http.control, &caller)?;
            let chat = http
                .library
                .chat(&http.control, &caller, &service, &access, &id)?;
            let turns = chat
                .conversation
                .messages
                .iter()
                .map(|turn| public_turn(&access, turn))
                .collect::<Result<Vec<_>>>()?;
            access.check(&http.control,&caller)?;
            json!({"conversation_id":id,"turns":turns,
                "conversation":workspace::conversation(&access,&chat)?})
        }
        (Method::POST, "/enterprise/folder/create") => {
            let input = body::<FolderCreation>(request).await?;
            json!({"folder_id":http.library.create(&http.control,&caller,input,request_id)?})
        }
        (Method::POST, "/enterprise/folder/restore") => {
            let input = body::<FolderId>(request).await?;
            let http = http.clone();
            let id = request_id.to_owned();
            let disconnected = disconnected.clone();
            tokio::task::spawn_blocking(move || http.library.restore_folder(&http.control, &caller, &input.folder_id, &id, &disconnected)).await??;
            Value::Null
        }
        (Method::POST, "/enterprise/folder/rename") => {
            let input = body::<Rename>(request).await?;
            let worker = http.clone();
            let id = request_id.to_owned();
            tokio::task::spawn_blocking(move || worker.library.rename(&worker.control, &caller, input, &id)).await??;
            Value::Null
        }
        (Method::POST, "/enterprise/folder/delete") => {
            let input = body::<FolderId>(request).await?;
            http.library
                .delete_folder(&http.control, &caller, &input.folder_id, request_id)?;
            Value::Null
        }
        (Method::GET, "/enterprise/folder/index") => {
            let folder = query(&request, "folder_id")?;
            json!(http.library.folder_index_options(&http.control, &caller, &folder)?)
        }
        (Method::POST, "/enterprise/folder/index") => {
            let input = body::<FolderIndexSave>(request).await?;
            let http = http.clone();
            let id = request_id.to_owned();
            let disconnected = disconnected.clone();
            tokio::task::spawn_blocking(move || http.library.save_folder_index_options(
                &http.control, &caller, &input.folder_id, &input.options, input.rebuild, &id, &disconnected,
            )).await??;
            Value::Null
        }
        (Method::GET, "/enterprise/download-policy") => {
            json!(http.library.download_settings(&http.control, &caller)?)
        }
        (Method::POST, "/enterprise/download-policy") => {
            let input = body(request).await?;
            json!(http.library.save_download_settings(&http.control, &caller, input, request_id)?)
        }
        (Method::GET, "/enterprise/folder/access" | "/enterprise/folder/share-preview") => {
            let preview = request.uri().path() == "/enterprise/folder/share-preview";
            let second_key = if preview { "organization_id" } else { "member_id" };
            let raw = request.uri().query().ok_or_else(control::invalid)?;
            let url = reqwest::Url::parse(&format!("http://local/?{raw}")).map_err(|_| control::invalid())?;
            let (mut folder, mut second) = (None, None);
            for (key, value) in url.query_pairs() {
                let id = uuid::Uuid::parse_str(&value).map_err(|_| control::invalid())?.to_string();
                match key.as_ref() {
                    "folder_id" if folder.is_none() => folder = Some(id),
                    name if name == second_key && second.is_none() => second = Some(id),
                    _ => return Err(control::invalid()),
                }
            }
            let folder = folder.ok_or_else(control::invalid)?;
            if preview {
                let organization = second.ok_or_else(control::invalid)?;
                http.library.share_preview(&http.control, &caller, &folder, &organization)?
            } else {
                http.library.folder_access(&http.control, &caller, &folder, second.as_deref())?
            }
        }
        (Method::GET, "/enterprise/folder/shares") => {
            let org = single_id(&request, "organization_id")?;
            http.library.folder_shares(&http.control, &caller, &org)?
        }
        (Method::POST, "/enterprise/folder/shares") => {
            if request.uri().query().is_some() { return Err(control::invalid()); }
            let change: crate::enterprise::library::ShareChange = body_with_limit(request, 1024 * 1024).await?;
            http.library.change_share(&http.control, &caller, change, request_id)?
        }
        (Method::GET, "/enterprise/folder/permissions") => {
            let folder = single_id(&request, "folder_id")?;
            http.library.permission_snapshot(&http.control, &caller, &folder)?
        }
        (Method::POST, "/enterprise/folder/permissions") => {
            let input = body::<Permissions>(request).await?;
            http.library
                .permissions(&http.control, &caller, input, request_id)?;
            Value::Null
        }
        (Method::GET, "/enterprise/files") => {
            let folder = query(&request, "folder_id")?;
            let removed = query(&request, "removed").is_ok_and(|value| value == "true");
            json!(http
                .library
                .files(&http.control, &caller, &folder, removed)?)
        }
        (Method::GET, "/enterprise/files/removed") => {
            json!(http.library.removed_files(&http.control, &caller)?)
        }
        (Method::POST, "/enterprise/upload") => {
            const LIMIT: usize = 512 * 1024 * 1024;
            let input: Upload = serde_json::from_str(&query(&request, "target")?)
                .map_err(|_| control::invalid())?;
            let staged = http
                .library
                .staging(&http.control, &caller, &input.folder_id)?;
            let mut target = tokio::fs::File::from_std(staged.reopen()?);
            let mut size = 0usize;
            while let Some(frame) =
                tokio::time::timeout(Duration::from_secs(60), request.body_mut().frame())
                    .await
                    .map_err(|_| control::invalid())?
            {
                if let Ok(data) = frame.map_err(|_| control::invalid())?.into_data() {
                    size = size.saturating_add(data.len());
                    if size > LIMIT {
                        return Err(Rejected(413, "file_too_large", "文件超过上传大小限制").into());
                    }
                    target.write_all(&data).await?;
                }
            }
            target.flush().await?;
            target.sync_all().await?;
            drop(target);
            if disconnected.is_cancelled() {
                return Err(control::stale());
            }
            json!(http
                .library
                .upload(&http.control, &caller, input, staged, request_id)?)
        }
        (Method::POST, "/enterprise/file/action") => {
            let input = body::<FileAction>(request).await?;
            http.library.file_action(
                &http.control,
                &caller,
                &input.file_id,
                input.revision,
                &input.action,
                request_id,
            )?;
            Value::Null
        }
        (Method::GET, "/enterprise/shared/version") => {
            json!({"version":SearchAccess::shared_version(&http.control,&caller)?})
        }
        (Method::GET, "/enterprise/shared") => {
            let access = http.library.shared_access(&http.control, &caller)?;
            access.shared_list(&http.control, &caller)?
        }
        (Method::GET, "/enterprise/file/preview") => {
            let id=query(&request,"file_id")?;
            let mut foreign=None;
            let (service,file)=if SearchAccess::is_shared(&id){
                let mut access=http.library.shared_access(&http.control,&caller)?;
                access.restrict(std::slice::from_ref(&id))?;
                let file=access.files.values().next().ok_or_else(control::missing)?.clone();
                let service=access.shared[&id].service.clone();
                foreign=Some(access);
                (service,file)
            }else{http.library.authorized_file(&http.control,&caller,&id)?};
            if query(&request, "revision").is_ok_and(|rev| rev != file.revision.to_string()) {
                return Err(Rejected(409, "source_changed", "引用来源已更新").into());
            }
            let document = service.store.document(&file.path).map_err(|_| {
                Rejected(
                    409,
                    "preview_unavailable",
                    "资料尚未完成解析或不支持正文预览",
                )
            })?;
            if document.source_path.is_some() {
                let verified: bool = service.store.connection().query_row(
                    "SELECT EXISTS(SELECT 1 FROM conversions WHERE source=? AND output=? AND output_hash=?
                     AND valid=1 AND substr(source_hash,-64)=?)",
                    rusqlite::params![crate::store::path_text(&file.path)?,document.path,document.hash,file.sha256],
                    |row| row.get(0),
                )?;
                if !verified { return Err(Rejected(409, "source_changed", "转换稿已更新，请等待索引完成").into()); }
            }
            if (document.source_path.is_none() && document.hash != file.sha256)
                || query(&request, "indexed_sha256").is_ok_and(|hash| hash != document.hash)
            {
                return Err(Rejected(409, "source_changed", "引用来源已更新").into());
            }
            http.control.read_scoped(&caller, |_, _| Ok(()))?;
            if let Some(access) = foreign {
                if access.document_hashes.get(&id) != Some(&document.hash) || crate::notes::is_note(&document.body) {
                    return Err(control::stale());
                }
                access.verify_bytes()?;
                access.check(&http.control, &caller)?;
            }
            json!({"name":file.name,"body":document.body,"file_id":file.id,"revision":file.revision,
                "id":document.id,"hash":document.hash,"converted":document.source_path.is_some()})
        }
        (Method::POST, "/enterprise/file/converted") => {
            let input = body::<ConvertedSave>(request).await?;
            let http = http.clone();
            let id = request_id.to_owned();
            let disconnected = disconnected.clone();
            let document = tokio::task::spawn_blocking(move || http.library.save_converted_document(
                &http.control, &caller, &input.file_id, input.revision, &input.expected_hash,
                &input.body, &id, &disconnected,
            )).await??;
            json!({"id":document.id,"name":document.name,"body":document.body,"hash":document.hash})
        }
        (Method::GET, "/enterprise/file/download") => {
            let file = http.library.authorized_download(
                &http.control,
                &caller,
                &query(&request, "file_id")?,
                query(&request, "revision").ok().as_deref(),
            )?;
            let source = tokio::fs::File::open(&file.path).await?;
            let length = source.metadata().await?.len();
            let name = percent_encoding::utf8_percent_encode(
                &file.name,
                percent_encoding::NON_ALPHANUMERIC,
            )
            .to_string();
            http.control.read_scoped(&caller, |_, _| Ok(()))?;
            #[cfg(feature = "test-fault-injection")]
            let mut hold = std::env::var_os("SAG_TEST_DOWNLOAD_GATE_DIR")
                .map(|dir| PathBuf::from(dir).join(format!("{}.arm", file.id)))
                .filter(|marker| marker.is_file());
            #[cfg(feature = "test-fault-injection")]
            let mut first = true;
            let frames = futures_util::stream::unfold(
                (source.take(length), http, caller, disconnected),
                move |(mut file, http, caller, disconnected)| {
                    #[cfg(feature = "test-fault-injection")]
                    let marker = if std::mem::take(&mut first) { None } else { hold.take() };
                    async move {
                        let mut buffer = vec![0; 64 * 1024];
                        let count = file.read(&mut buffer).await.ok()?;
                        // The acceptance build pauses only a selected fixture's second frame.
                        #[cfg(feature = "test-fault-injection")]
                        if let Some(marker) = marker {
                            if !hold_download_frame(marker, &disconnected).await {
                                return None;
                            }
                        }
                        if count == 0
                            || disconnected.is_cancelled()
                            || http.control.read_scoped(&caller, |_, _| Ok(())).is_err()
                        {
                            return None;
                        }
                        buffer.truncate(count);
                        Some((
                            Ok::<_, std::convert::Infallible>(Frame::data(Bytes::from(buffer))),
                            (file, http, caller, disconnected),
                        ))
                    }
                },
            );
            return Ok(Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                // Clients must detect a response stopped before all authorized bytes arrived.
                .header(header::CONTENT_LENGTH, length)
                .header(
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename*=UTF-8''{name}"),
                )
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-request-id", request_id)
                .header("x-content-type-options", "nosniff")
                .body(StreamBody::new(frames).boxed())
                .expect("download response"));
        }
        _ => return Err(control::missing()),
    };
    Ok(response(StatusCode::OK, value))
}
