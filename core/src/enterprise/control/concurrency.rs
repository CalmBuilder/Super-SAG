//! Tenant request limits apply to verified callers for the lifetime of a response.
//! Keep the hot path independent of SQLite. Only changed counters are checkpointed.
use super::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change {
    tenant_id: String,
    limit: u16,
    version: i64,
}

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    peak: usize,
    peak_at: i64,
    reached: u64,
    reached_at: i64,
    reached_limit: usize,
    denied: u64,
    denied_at: i64,
    reason: String,
}

#[derive(Clone, Default)]
struct Department {
    current: usize,
    limit: usize,
    version: i64,
    history: History,
    persisted_hits: u64,
    dirty: bool,
}

#[derive(Default)]
struct Active {
    total: usize,
    tenants: HashMap<String, Department>,
}

pub(crate) struct Admission {
    total: usize,
    per_tenant: usize,
    active: Mutex<Active>,
}

pub(crate) struct Permit {
    admission: Arc<Admission>,
    tenant: String,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut active = self.admission.active.lock().unwrap();
        active.total -= 1;
        active.tenants.get_mut(&self.tenant).unwrap().current -= 1;
    }
}

impl Admission {
    pub(crate) fn load(control: &Control, limit: u16) -> Result<Arc<Self>> {
        let limit = usize::from(limit);
        let total = limit - (limit / 4).min(4);
        let mut active = Active::default();
        control.read(|db| {
            let mut stmt = db.prepare(
                "SELECT tenant_id,request_limit,version,history FROM tenant_concurrency",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let history: History = match row.get::<_, Option<String>>(3)? {
                    Some(raw) => serde_json::from_str(&raw)?,
                    None => History::default(),
                };
                active.tenants.insert(
                    row.get(0)?,
                    Department {
                        limit: row.get(1)?,
                        version: row.get(2)?,
                        persisted_hits: history.reached,
                        history,
                        ..Default::default()
                    },
                );
            }
            Ok(())
        })?;
        Ok(Arc::new(Self {
            total,
            per_tenant: total - (limit / 8).min(2),
            active: Mutex::new(active),
        }))
    }

    fn effective(&self, limit: usize) -> usize {
        if limit == 0 {
            self.per_tenant
        } else {
            limit.min(self.per_tenant)
        }
    }

    pub(crate) fn enter(
        self: &Arc<Self>,
        tenant: &str,
        request: &str,
    ) -> Result<Permit, attempts::Limit> {
        let mut active = self.active.lock().unwrap();
        let total = active.total;
        let d = active.tenants.entry(tenant.to_owned()).or_default();
        let limit = self.effective(d.limit);
        if d.current >= limit || total >= self.total {
            let reason = if d.current >= limit {
                "tenant"
            } else {
                "global"
            };
            d.history.denied += 1;
            d.history.denied_at = now();
            d.history.reason = reason.into();
            d.dirty = true;
            let current = d.current;
            drop(active);
            events::concurrency_denied(request, tenant, reason, current, limit);
            return Err(attempts::Limit::Busy);
        }
        d.current += 1;
        if d.current > d.history.peak {
            d.history.peak = d.current;
            d.history.peak_at = now();
            d.dirty = true;
        }
        if d.current == limit {
            d.history.reached += 1;
            d.history.reached_at = now();
            d.history.reached_limit = limit;
            d.dirty = true;
        }
        active.total += 1;
        Ok(Permit {
            admission: self.clone(),
            tenant: tenant.into(),
        })
    }

    fn summary(&self, d: &Department) -> Value {
        json!({"active_requests":d.current,"limit":d.limit,"effective_limit":self.effective(d.limit),
               "version":d.version,"history":d.history})
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn diagnostics(&self, tenants: &mut serde_json::Map<String, Value>) {
        let active = self.active.lock().unwrap();
        for (tenant, d) in &active.tenants {
            let row = tenants.entry(tenant.clone()).or_insert_with(|| json!({}));
            row["active_requests"] = json!(d.current);
            row["concurrency_limit"] = json!(self.effective(d.limit));
            row["concurrency_peak"] = json!(d.history.peak);
            row["concurrency_denied"] = json!(d.history.denied);
        }
    }

    pub(crate) fn report(&self, control: &Control, session: &Session) -> Result<Value> {
        let tenants = control.read(|db| {
            platform::admin(db, session)?;
            let mut stmt = db.prepare(
                "SELECT id,name FROM tenants WHERE state!='provisioning' ORDER BY name,id",
            )?;
            let list = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(list)
        })?;
        // Never serialize the admin response under the lock used for admissions.
        let (total, rows) = {
            let active = self.active.lock().unwrap();
            let rows = tenants
                .into_iter()
                .map(|(id, name)| {
                    let d = active.tenants.get(&id).cloned().unwrap_or_default();
                    (id, name, d)
                })
                .collect::<Vec<_>>();
            (active.total, rows)
        };
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(id, name, d)| {
                let mut row = self.summary(&d);
                row["tenant_id"] = Value::String(id);
                row["name"] = Value::String(name);
                row
            })
            .collect();
        Ok(json!({"active_requests":total,"global_limit":self.total,
                  "default_limit":self.per_tenant,"tenants":rows}))
    }

    pub(crate) fn change(
        &self,
        control: &Control,
        session: &Session,
        change: Change,
        request: &str,
    ) -> Result<Value> {
        let Change {
            tenant_id,
            limit,
            version,
        } = change;
        let new_version = control.write(|db| {
            let actor = platform::admin(db, session)?;
            if usize::from(limit) > self.per_tenant || version < 0 {
                return Err(invalid());
            }
            let (previous, revision): (u16, i64) = db.query_row(
                "SELECT coalesce(c.request_limit,0),coalesce(c.version,0) FROM tenants t
                 LEFT JOIN tenant_concurrency c ON c.tenant_id=t.id WHERE t.id=? AND t.state!='provisioning'",
                [&tenant_id], |r| Ok((r.get(0)?, r.get(1)?)),
            ).optional()?.ok_or_else(missing)?;
            if revision != version {
                return Err(Rejected(409, "concurrency_changed", "并发上限已更新，请刷新后重试").into());
            }
            if limit == previous {
                return Ok(revision);
            }
            let next = revision.checked_add(1).ok_or_else(invalid)?;
            let written = db.execute(
                "INSERT INTO tenant_concurrency(tenant_id,request_limit,version) VALUES(?,?,?)
                 ON CONFLICT(tenant_id) DO UPDATE SET request_limit=excluded.request_limit,version=excluded.version",
                params![tenant_id, limit, next],
            )?;
            ensure!(written == 1, "部门并发上限保存失败");
            events::Event {
                tenant: Some(&tenant_id),
                actor: ("user", &actor.user_id),
                request,
                action: "concurrency_limit_changed",
                resource: &format!("from={previous} to={limit}"),
                stage: "completed",
                result: "ok",
            }.insert(db)?;
            Ok(next)
        })?;
        // Publish only committed policies. Concurrent saves can resume out of commit order.
        let mut active = self.active.lock().unwrap();
        let d = active.tenants.entry(tenant_id).or_default();
        if new_version > d.version {
            d.version = new_version;
            d.limit = usize::from(limit);
        }
        Ok(self.summary(d))
    }

    pub(crate) fn flush(&self, control: &Control) -> Result<()> {
        let changes: Vec<_> = self
            .active
            .lock()
            .unwrap()
            .tenants
            .iter()
            .filter(|(_, d)| d.dirty)
            .map(|(tenant, d)| (tenant.clone(), d.history.clone(), d.persisted_hits))
            .collect();
        if changes.is_empty() {
            return Ok(());
        }
        control.write(|db| {
            for (tenant, h, previous) in &changes {
                let written = db.execute(
                    "INSERT INTO tenant_concurrency(tenant_id,history) VALUES(?,?)
                    ON CONFLICT(tenant_id) DO UPDATE SET history=excluded.history",
                    params![tenant, serde_json::to_string(h)?],
                )?;
                ensure!(written == 1, "部门并发历史保存失败");
                if h.reached > *previous {
                    let details = format!(
                        "hits={} last_limit={} last_at={}",
                        h.reached - previous,
                        h.reached_limit,
                        h.reached_at
                    );
                    audit(
                        db,
                        Some(tenant),
                        None,
                        &id(),
                        "concurrency_reached",
                        &details,
                    )?;
                }
            }
            Ok(())
        })?;
        let mut active = self.active.lock().unwrap();
        for (tenant, h, _) in changes {
            let d = active.tenants.get_mut(&tenant).unwrap();
            d.persisted_hits = h.reached;
            d.dirty = d.history != h;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrency_burst_checkpoint_and_restart() -> Result<()> {
        let root = tempfile::tempdir()?;
        let data = root.path().join("data");
        let tenant = Control::initialize_with_admin(
            &data,
            "owner",
            "fixture-password",
            "fixture",
            None,
            true,
        )?;
        let control = Control::open(&data)?;
        for (cap, total, per_tenant) in [
            (1, 1, 1),
            (4, 3, 3),
            (8, 6, 5),
            (64, 60, 58),
            (1024, 1020, 1018),
            (65535, 65531, 65529),
        ] {
            let state = Admission::load(&control, cap)?;
            assert_eq!((state.total, state.per_tenant), (total, per_tenant));
        }
        let state = Admission::load(&control, 8)?;
        let barrier = std::sync::Barrier::new(33);
        std::thread::scope(|scope| {
            for _ in 0..32 {
                scope.spawn(|| {
                    barrier.wait();
                    let _permit = state.enter(&tenant, "test");
                    barrier.wait();
                    barrier.wait();
                });
            }
            barrier.wait();
            barrier.wait();
            let used = state.active.lock().unwrap().total;
            barrier.wait();
            assert_eq!(used, 5);
        });
        assert_eq!(state.active.lock().unwrap().total, 0);
        let db = Connection::open(data.join("control.sqlite"))?;
        db.execute_batch("CREATE TRIGGER reject BEFORE INSERT ON audit_logs WHEN NEW.action='concurrency_reached' BEGIN SELECT RAISE(ABORT,'fault'); END")?;
        assert!(state.flush(&control).is_err());
        assert!(!db.prepare("SELECT 1 FROM tenant_concurrency")?.exists([])?);
        db.execute_batch("DROP TRIGGER reject")?;
        state.flush(&control)?;
        state.flush(&control)?;
        let events: i64 = db.query_row(
            "SELECT count(*) FROM audit_logs WHERE action='concurrency_reached'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(events, 1);
        let restored = Admission::load(&control, 1)?;
        let active = restored.active.lock().unwrap();
        let d = &active.tenants[&tenant];
        assert_eq!(
            (
                d.current,
                d.history.peak,
                d.history.reached,
                d.history.denied
            ),
            (0, 5, 1, 27)
        );
        Ok(())
    }
}
