// Bound expensive requests after authentication. No waiters hold sockets.
use super::{Arc, BodyExt, HashMap, HttpResponse, Limit, Mutex};

pub(super) struct Admission {
    total: usize,
    per_tenant: usize,
    active: Mutex<Active>,
}

#[derive(Default)]
struct Active {
    total: usize,
    tenants: HashMap<String, usize>,
}

pub(super) struct Permit {
    admission: Arc<Admission>,
    tenant: String,
}

impl Admission {
    pub(super) fn new(limit: u16) -> Arc<Self> {
        let limit = usize::from(limit);
        let total = limit - (limit / 4).min(4);
        Arc::new(Self {
            total,
            per_tenant: total - (limit / 8).min(2),
            active: Mutex::default(),
        })
    }

    pub(super) fn enter(self: &Arc<Self>, tenant: &str) -> Result<Permit, Limit> {
        let mut active = self.active.lock().unwrap();
        if active.total >= self.total
            || active.tenants.get(tenant).copied().unwrap_or(0) >= self.per_tenant
        {
            return Err(Limit::Busy);
        }
        active.total += 1;
        *active.tenants.entry(tenant.to_owned()).or_default() += 1;
        Ok(Permit {
            admission: self.clone(),
            tenant: tenant.into(),
        })
    }
}

impl Permit {
    pub(super) fn hold(self, response: HttpResponse) -> HttpResponse {
        // Streaming responses outlive the handler. Drop with the body on EOF or disconnect.
        response.map(|body| {
            body.map_frame(move |frame| {
                let _keep_alive = &self;
                frame
            })
            .boxed()
        })
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut active = self.admission.active.lock().unwrap();
        active.total -= 1;
        let count = active.tenants.get_mut(&self.tenant).unwrap();
        *count -= 1;
        if *count == 0 {
            active.tenants.remove(&self.tenant);
        }
    }
}

pub(super) fn metered(path: &str) -> bool {
    matches!(
        path,
        "/enterprise/events"
            | "/enterprise/ask"
            | "/enterprise/search"
            | "/enterprise/summary"
            | "/enterprise/file/fold"
            | "/enterprise/upload"
            | "/enterprise/attachment"
            | "/enterprise/file/download"
            | "/enterprise/explore/overview"
            | "/enterprise/explore/graph"
            | "/enterprise/explore/evidence"
    )
}
