//! Request IDs are server-generated. Keep only the masked peer and verified identities.
//! Blocking workers and async handlers share the same request ID.
use super::*;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, LazyLock,
    },
    time::Instant,
};
use tokio::sync::Semaphore;

#[derive(Default, Clone)]
struct Context {
    source: String,
    tenant: Option<String>,
    actor: Option<(&'static str, String)>,
    policy: bool,
    export_started: bool,
    concurrency: Option<String>,
    target: String,
}

static ACTIVE: LazyLock<Mutex<HashMap<String, Context>>> = LazyLock::new(Default::default);
static PENDING: Semaphore = Semaphore::const_new(128);
static LOST: AtomicU64 = AtomicU64::new(0);

fn mask(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(ip) => format!("{}/24", std::net::Ipv4Addr::from(u32::from(ip) & !255)),
        IpAddr::V6(ip) => format!(
            "{}/64",
            std::net::Ipv6Addr::from(u128::from(ip) & (u128::MAX << 64))
        ),
    }
}

pub(crate) struct RequestAudit(String);
impl RequestAudit {
    pub(crate) fn new(request: &str, peer: IpAddr) -> Self {
        ACTIVE.lock().unwrap().insert(
            request.into(),
            Context {
                source: mask(peer),
                ..Default::default()
            },
        );
        Self(request.to_owned())
    }
}
impl Drop for RequestAudit {
    fn drop(&mut self) {
        ACTIVE.lock().unwrap().remove(&self.0);
    }
}

pub(crate) fn request_tenant(request: &str) -> Option<String> {
    ACTIVE.lock().unwrap().get(request)?.tenant.clone()
}

pub(crate) fn concurrency_denied(request: &str, tenant: &str, reason: &str, current: usize, limit: usize) {
    if let Some(ctx) = ACTIVE.lock().unwrap().get_mut(request) {
        ctx.tenant = Some(tenant.into());
        ctx.concurrency = Some(format!("reason={reason} active={current} limit={limit}"));
    }
}

pub(crate) fn identify(
    request: &str,
    tenant: Option<&str>,
    kind: &'static str,
    actor: &str,
    policy: bool,
) {
    if let Some(ctx) = ACTIVE.lock().unwrap().get_mut(request) {
        ctx.actor = Some((kind, actor.into()));
        ctx.tenant = tenant.map(str::to_owned);
        ctx.policy = policy;
    }
}

pub(super) fn export_started(request: &str) {
    if let Some(ctx) = ACTIVE.lock().unwrap().get_mut(request) {
        ctx.export_started = true;
    }
}
pub(super) fn target(request: &str, id: &str) {
    if let Some(ctx) = ACTIVE.lock().unwrap().get_mut(request) {
        ctx.target = id.to_owned();
    }
}

pub(crate) fn program_action(path: &str) -> &'static str {
    match path {
        "/mcp" => "/mcp",
        "/v1/mcp" => "delegated_mcp",
        "/v1/delegation/resolve" => "application_member_resolved",
        "/v1/delegation/start" => "delegation_requested",
        "/v1/delegation/exchange" => "delegation_issued",
        "/v1/delegation/revoke" => "delegation_revoked",
        "/v1/knowledge/search" => "knowledge_search",
        "/v1/knowledge/evidence" => "knowledge_evidence",
        "/v1/knowledge/validate" => "knowledge_validate",
        "/v1/me" => "me",
        "/v1/me/knowledge-scopes" => "knowledge_scopes",
        "/v1/status" => "/v1/status",
        "/v1/folders" => "/v1/folders",
        "/v1/search" => "/v1/search",
        _ => "/v1/*",
    }
}

// The transaction closure is synchronous and cannot move between threads.
// Remember whether this control connection has an audit row awaiting COMMIT.
thread_local! {
    static AUDITED: std::cell::Cell<*const Connection> = const { std::cell::Cell::new(std::ptr::null()) };
}

pub(super) fn unavailable() -> anyhow::Error {
    Rejected(503, "audit_unavailable", "审计记录暂不可用").into()
}

pub(super) fn commit<T>(
    tx: Transaction<'_>,
    f: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    AUDITED.set(std::ptr::null());
    let result = f(&tx)?;
    let audited = std::ptr::eq(AUDITED.replace(std::ptr::null()), &*tx);
    tx.commit()
        .map_err(|err| if audited { unavailable() } else { err.into() })?;
    Ok(result)
}

pub(super) struct Event<'a> {
    pub tenant: Option<&'a str>,
    pub actor: (&'a str, &'a str),
    pub request: &'a str,
    pub action: &'a str,
    pub resource: &'a str,
    pub stage: &'a str,
    pub result: &'a str,
}
pub(super) fn source(request: &str) -> String {
    ACTIVE
        .lock()
        .unwrap()
        .get(request)
        .map(|c| c.source.clone())
        .unwrap_or_default()
}

impl Event<'_> {
    pub fn insert(&self, db: &Connection) -> Result<()> {
        self.insert_with_source(db, &source(self.request))
    }
    pub(super) fn insert_with_source(&self, db: &Connection, source: &str) -> Result<()> {
        let written=db.execute("INSERT INTO audit_logs(tenant_id,actor_type,actor_id,request_id,action,resource_id,created_at,stage,result,source)
            VALUES(?,?,?,?,?,?,?,?,?,?)",params![self.tenant,self.actor.0,self.actor.1,self.request,self.action,self.resource,now(),self.stage,self.result,source]);
        if !matches!(written, Ok(1)) {
            return Err(unavailable());
        }
        AUDITED.set(db);
        Ok(())
    }
}

pub(super) fn lost() {
    let count = LOST.fetch_add(1, Ordering::Relaxed) + 1;
    eprintln!("企业审计记录缺失 audit_lost_total={count}");
}

// Called after the business transaction has ended. Do not queue an unbounded
// number of blocking tasks or let audit contention change a rejection response.
pub(crate) async fn rejection(
    control: Arc<Control>,
    request: &str,
    action: &'static str,
    status: u16,
    reauth: bool,
) {
    let ctx = ACTIVE
        .lock()
        .unwrap()
        .get(request)
        .cloned()
        .unwrap_or_default();
    if ctx.export_started {
        return;
    }
    let Ok(permit) = PENDING.try_acquire() else {
        lost();
        return;
    };
    let request = request.to_owned();
    let deadline = Instant::now() + Duration::from_secs(1);
    let task = tokio::task::spawn_blocking(move || -> Result<()> {
        let _permit = permit;
        let actor = ctx
            .actor
            .as_ref()
            .map(|(kind, id)| (*kind, id.as_str()))
            .unwrap_or(("unknown", "unknown"));
        let auth = reauth
            || action == "login"
            || (actor.0 == "unknown" && status == 401)
            || (status == 429 && matches!(action, "password_changed" | "password_reset"));
        let details = ctx.concurrency.as_ref().map(|info| format!("{info} operation={action}"));
        let event = Event {
            tenant: ctx.tenant.as_deref(),
            actor,
            request: &request,
            action: if details.is_some() { "concurrency_denied" } else { action },
            resource: details.as_deref().unwrap_or(&ctx.target),
            stage: if action == "audit_export" {
                "aborted"
            } else if auth {
                "authentication"
            } else {
                "authorization"
            },
            result: if action == "audit_export" {
                "denied"
            } else if reauth || (auth && status == 401 && !ctx.policy) {
                "failed"
            } else {
                "denied"
            },
        };
        bounded_write(&control, &event, &ctx.source, deadline)
    });
    if !matches!(
        tokio::time::timeout_at(deadline.into(), task).await,
        Ok(Ok(Ok(())))
    ) {
        lost();
    }
}

pub(super) fn bounded_write(
    control: &Control,
    event: &Event<'_>,
    source: &str,
    deadline: Instant,
) -> Result<()> {
    loop {
        ensure!(Instant::now() < deadline, "审计等待超时");
        if let Ok(mut db) = control.db.try_lock() {
            db.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
            let result = Control::transaction(&mut db, |tx| {
                ensure!(Instant::now() < deadline, "审计等待超时");
                event.insert_with_source(tx, source)
            });
            db.busy_timeout(Duration::from_secs(5))?;
            return result;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

// Body drop can run on an async executor, including when the peer stops reading.
pub(super) fn abort_export(
    control: Arc<Control>,
    tenant: Option<String>,
    actor: String,
    request: String,
    source: String,
    denied: bool,
) {
    let Ok(permit) = PENDING.try_acquire() else {
        lost();
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    let save = move || {
        let _permit = permit;
        let event = Event {
            tenant: tenant.as_deref(),
            actor: (if tenant.is_some() { "member" } else { "user" }, &actor),
            request: &request,
            action: "audit_export",
            resource: "",
            stage: "aborted",
            result: if denied { "denied" } else { "failed" },
        };
        if bounded_write(&control, &event, &source, deadline).is_err() {
            lost()
        }
    };
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn_blocking(save);
    } else {
        save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bounded_rejections() -> Result<()> {
        let root = tempfile::tempdir()?;
        let data = root.path().join("data");
        Control::initialize(&data, "owner", "fixture-password", "fixture", None)?;
        let control = Arc::new(Control::open(&data)?);
        let held = PENDING.try_acquire_many(128).unwrap();
        let before = LOST.load(Ordering::Relaxed);
        rejection(control.clone(), "overflow", "login", 429, false).await;
        assert_eq!(LOST.load(Ordering::Relaxed), before + 1);
        let _audit = RequestAudit::new("already", "127.0.0.1".parse()?);
        export_started("already");
        rejection(control.clone(), "already", "audit_export", 403, false).await;
        assert_eq!(LOST.load(Ordering::Relaxed), before + 1);
        abort_export(
            control.clone(),
            None,
            "user".into(),
            "full".into(),
            String::new(),
            false,
        );
        assert_eq!(LOST.load(Ordering::Relaxed), before + 2);
        drop(held);
        let before = LOST.load(Ordering::Relaxed);
        let lock = Connection::open(data.join("control.sqlite"))?;
        lock.execute_batch("BEGIN IMMEDIATE")?;
        let start = Instant::now();
        abort_export(
            control.clone(),
            None,
            "user".into(),
            "busy".into(),
            String::new(),
            false,
        );
        assert!(start.elapsed() < Duration::from_millis(100));
        rejection(control.clone(), "timeout", "login", 401, false).await;
        while LOST.load(Ordering::Relaxed) < before + 2
            && start.elapsed() < Duration::from_millis(1250)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(start.elapsed() < Duration::from_millis(1300));
        lock.execute_batch("ROLLBACK")?;
        assert_eq!(LOST.load(Ordering::Relaxed), before + 2);
        rejection(control.clone(), "retry", "login", 401, false).await;
        let ids: String = lock.query_row(
            "SELECT group_concat(request_id) FROM audit_logs WHERE action='login'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(ids, "retry");
        Ok(())
    }

    #[test]
    fn networks() {
        for (ip, expected) in [
            ("192.0.2.41", "192.0.2.0/24"),
            ("::ffff:192.0.2.41", "192.0.2.0/24"),
            ("2001:db8:1234:1:2:3:4:5", "2001:db8:1234:1::/64"),
        ] {
            assert_eq!(mask(ip.parse().unwrap()), expected);
        }
    }
}
