//! D3. Snapshots retain predicates and bounds, never a database transaction.
use super::*;
use rusqlite::types::Value as Sql;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc, time::Instant};
use tokio_util::sync::CancellationToken;

const HEADER: &str =
    "id,tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,stage";
const BATCH: usize = 500;
fn expired() -> anyhow::Error {
    Rejected(409, "snapshot_expired", "快照已过期，请重新查询").into()
}
fn large() -> anyhow::Error {
    Rejected(413, "export_too_large", "请缩小审计查询范围").into()
}

#[derive(Clone, PartialEq)]
struct Viewer {
    digest: String,
    user: String,
    platform: bool,
    tenant: Option<String>,
    member: Option<String>,
    version: i64,
    acl: i64,
}
impl Viewer {
    fn load(db: &Connection, digest: &str, entry: Option<(&str, i64)>) -> Result<Self> {
        let session = auth(db, digest)?;
        let acl = if let Some((tenant, version)) = entry {
            let s = scope(db, digest, tenant, version)?;
            s.administer_members()?;
            s.acl_version
        } else {
            if !session.is_system_admin {
                return Err(denied());
            }
            0
        };
        Ok(Self {
            digest: session.digest,
            user: session.user_id,
            platform: entry.is_none(),
            tenant: session.tenant_id,
            member: session.member_id,
            version: session.scope_version,
            acl,
        })
    }
    fn verify(&self, db: &Connection) -> Result<()> {
        let entry = if self.platform {
            None
        } else {
            Some((self.tenant.as_deref().ok_or_else(denied)?, self.version))
        };
        if &Self::load(db, &self.digest, entry)? != self {
            return Err(stale());
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq)]
struct Filter {
    tenant: Option<String>,
    predicates: Vec<(&'static str, Sql)>,
}
type Args = HashMap<String, String>;
fn number(args: &mut Args, k: &str) -> Result<Option<i64>> {
    args.remove(k)
        .map(|v| {
            v.parse::<i64>()
                .ok()
                .filter(|_| v.bytes().all(|b| b.is_ascii_digit()))
                .ok_or_else(invalid)
        })
        .transpose()
}
fn parse(raw: &str) -> Result<Args> {
    let malformed = raw.match_indices('%').any(|(i, _)| {
        !raw.as_bytes()
            .get(i + 1..i + 3)
            .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
    });
    if raw.len() > 4096 || raw.contains('#') || malformed {
        return Err(invalid());
    }
    let url = reqwest::Url::parse(&format!("http://local/?{raw}")).map_err(|_| invalid())?;
    let mut args = Args::new();
    for (k, v) in url.query_pairs() {
        if v.is_empty()
            || v.len() > 256
            || v.contains('\u{fffd}')
            || args.insert(k.into_owned(), v.into_owned()).is_some()
        {
            return Err(invalid());
        }
    }
    Ok(args)
}
impl Filter {
    fn take(args: &mut Args, v: &Viewer) -> Result<Self> {
        let mut tenant = args.remove("tenant_id");
        if !v.platform {
            if tenant.is_some() && tenant != v.tenant {
                return Err(denied());
            }
            tenant = v.tenant.clone();
        }
        if args.contains_key("actor_id") && !args.contains_key("actor_type")
            || args.get("actor_type").is_some_and(|t| {
                !matches!(
                    t.as_str(),
                    "user" | "member" | "deployment" | "unknown" | "api_key" | "application"
                )
            })
            || args
                .get("result")
                .is_some_and(|r| !matches!(r.as_str(), "ok" | "failed" | "denied"))
        {
            return Err(invalid());
        }
        let mut predicates = vec![];
        if let Some(t) = &tenant {
            predicates.push(("tenant_id=?", Sql::Text(t.clone())))
        }
        for (k, sql) in [
            ("action", "action=?"),
            ("result", "result=?"),
            ("actor_type", "actor_type=?"),
            ("actor_id", "actor_id=?"),
        ] {
            if let Some(x) = args.remove(k) {
                predicates.push((sql, Sql::Text(x)))
            }
        }
        let (from, to) = (number(args, "from")?, number(args, "to")?);
        if matches!((from,to),(Some(a),Some(b)) if a>=b) {
            return Err(invalid());
        }
        if let Some(x) = from {
            predicates.push(("created_at>=?", Sql::Integer(x)))
        }
        if let Some(x) = to {
            predicates.push(("created_at<?", Sql::Integer(x)))
        }
        Ok(Self { tenant, predicates })
    }
}

fn generation(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT generation FROM audit_retention WHERE id=1",
        [],
        |r| r.get(0),
    )?)
}

#[derive(Clone)]
struct Snapshot {
    viewer: Viewer,
    filter: Filter,
    max: i64,
    generation: i64,
    expires: Instant,
    cursor: i64,
    limit: usize,
}
impl Snapshot {
    fn check(&self, db: &Connection) -> Result<()> {
        self.viewer.verify(db)?;
        if Instant::now() >= self.expires || generation(db)? != self.generation {
            return Err(expired());
        }
        Ok(())
    }
    fn rows(&self, db: &Connection, after: i64, n: usize) -> Result<Vec<Value>> {
        let source = if self.viewer.platform { ",source" } else { "" };
        let mut sql = format!("SELECT {HEADER}{source} FROM audit_logs WHERE id<=?");
        let mut values = vec![Sql::Integer(self.max)];
        if after > 0 {
            sql.push_str(" AND id<?");
            values.push(Sql::Integer(after))
        }
        for (p, x) in &self.filter.predicates {
            sql.push_str(" AND ");
            sql.push_str(p);
            values.push(x.clone())
        }
        sql.push_str(" ORDER BY id DESC LIMIT ?");
        values.push(Sql::Integer(n as i64));
        let mut stmt = db.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), |r| {
            let mut row = serde_json::Map::new();
            for (i, key) in r.as_ref().column_names().iter().enumerate() {
                let value = if i == 0 || i == 8 {
                    Value::from(r.get::<_, i64>(i)?)
                } else {
                    Value::from(r.get::<_, Option<String>>(i)?)
                };
                row.insert(key.to_string(), value);
            }
            Ok(Value::Object(row))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
#[derive(Default)]
pub(crate) struct Snapshots(Mutex<HashMap<String, Snapshot>>);
pub(crate) enum Output {
    Page(Value),
    Csv(Box<Export>),
}

enum PageOrExport {
    Page(Value),
    Export(Snapshot),
}

impl Snapshots {
    pub(crate) fn query(
        &self,
        control: Arc<Control>,
        session: &Session,
        entry: Option<(&str, i64)>,
        request: &str,
        raw: &str,
        stop: CancellationToken,
    ) -> Result<Output> {
        let deadline = Instant::now() + Duration::from_secs(120);
        let result = control.read(|db| self.page(db, session, entry, request, raw))?;
        match result {
            PageOrExport::Page(page) => Ok(Output::Page(page)),
            PageOrExport::Export(snap) => {
                let mut e = Box::new(Export {
                    control,
                    snap,
                    request: request.into(),
                    source: events::source(request),
                    stop,
                    deadline,
                    hash: Sha256::new(),
                    after: 0,
                    count: 0,
                    done: true,
                    denied: false,
                });
                e.record("started", "ok")?;
                events::export_started(request);
                e.done = false;
                e.preflight()?;
                Ok(Output::Csv(e))
            }
        }
    }
    fn page(
        &self,
        db: &Connection,
        session: &Session,
        entry: Option<(&str, i64)>,
        request: &str,
        raw: &str,
    ) -> Result<PageOrExport> {
        let tx = db.unchecked_transaction()?;
        let viewer = Viewer::load(&tx, &session.digest, entry)?;
        if !viewer.platform {
            events::identify(
                request,
                viewer.tenant.as_deref(),
                "member",
                viewer.member.as_deref().ok_or_else(denied)?,
                false,
            )
        }
        let mut args = parse(raw)?;
        let filter = Filter::take(&mut args, &viewer)?;
        let csv = match args.remove("format").as_deref() {
            None => false,
            Some("csv") => true,
            _ => return Err(invalid()),
        };
        let key = args.remove("snapshot_id");
        let max = number(&mut args, "snapshot_max_id")?;
        let after = number(&mut args, "after_id")?;
        let limit = number(&mut args, "limit")?;
        if !args.is_empty()
            || csv && (limit.is_some() || after.is_some())
            || !(1..=100).contains(&limit.unwrap_or(50))
        {
            return Err(invalid());
        }
        let limit = limit.unwrap_or(50) as usize;
        let mut cache = self.0.lock().map_err(|_| expired())?;
        let gen = generation(&tx)?;
        cache.retain(|_, s| s.expires > Instant::now() && s.generation == gen);
        let (key, mut snap) = match (key, max, after) {
            (None, None, None) if !csv => {
                if cache.len() >= 1024 {
                    return Err(attempts::Limit::Busy.into());
                }
                let max = match &filter.tenant {
                    Some(t) => tx.query_row(
                        "SELECT coalesce(max(id),0) FROM audit_logs WHERE tenant_id=?",
                        [t],
                        |r| r.get(0),
                    )?,
                    None => {
                        tx.query_row("SELECT coalesce(max(id),0) FROM audit_logs", [], |r| {
                            r.get(0)
                        })?
                    }
                };
                (
                    id(),
                    Snapshot {
                        viewer,
                        filter,
                        max,
                        generation: gen,
                        expires: Instant::now() + Duration::from_secs(600),
                        cursor: 0,
                        limit,
                    },
                )
            }
            (Some(key), Some(max), cursor) if csv || cursor.is_some_and(|a| a > 0) => {
                Uuid::parse_str(&key).map_err(|_| invalid())?;
                let snap = cache.get(&key).ok_or_else(expired)?;
                if viewer.digest != snap.viewer.digest
                    || viewer.platform != snap.viewer.platform
                    || filter != snap.filter
                    || snap.max != max
                    || (!csv && (Some(snap.cursor) != cursor || snap.limit != limit))
                {
                    return Err(invalid());
                }
                snap.check(&tx)?;
                (key, snap.clone())
            }
            _ => return Err(invalid()),
        };
        if csv {
            return Ok(PageOrExport::Export(snap));
        }
        let mut items = snap.rows(&tx, snap.cursor, limit + 1)?;
        snap.cursor = if items.len() > limit {
            items.pop();
            items[limit - 1]["id"].as_i64().unwrap()
        } else {
            0
        };
        let page = json!({"items":items,"snapshot_id":key,"next_cursor":snap.cursor,"snapshot_max_id":snap.max});
        cache.insert(key, snap);
        Ok(PageOrExport::Page(page))
    }
}

fn csv(rows: &[Value], header: bool, platform: bool) -> String {
    let mut out = String::new();
    if header {
        out.push_str(HEADER);
        if platform {
            out.push_str(",source")
        }
        out.push('\n')
    }
    for row in rows {
        for (i, v) in row.as_object().unwrap().values().enumerate() {
            if i > 0 {
                out.push(',')
            }
            if v.is_number() {
                out.push_str(&v.to_string());
                continue;
            }
            let text = v.as_str().unwrap_or("");
            let quote = text.contains([',', '"', '\n', '\r']);
            if quote {
                out.push('"')
            }
            if text.starts_with(['\t', '\r']) || text.trim_start().starts_with(['=', '+', '-', '@'])
            {
                out.push('\'')
            }
            out.push_str(&text.replace('"', "\"\""));
            if quote {
                out.push('"')
            }
        }
        out.push('\n')
    }
    out
}

pub(crate) struct Export {
    control: Arc<Control>,
    snap: Snapshot,
    request: String,
    source: String,
    stop: CancellationToken,
    deadline: Instant,
    hash: Sha256,
    after: i64,
    count: usize,
    done: bool,
    denied: bool,
}
impl Export {
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    fn check(&self, db: &Connection) -> Result<()> {
        self.snap.check(db)?;
        if self.stop.is_cancelled() || Instant::now() >= self.deadline {
            return Err(expired());
        }
        Ok(())
    }
    fn record(&self, stage: &str, result: &str) -> Result<()> {
        let v = &self.snap.viewer;
        self.control
            .write(|db| {
                self.check(db)?;
                let (tenant, actor) = if v.platform {
                    (None, ("user", v.user.as_str()))
                } else {
                    (
                        v.tenant.as_deref(),
                        ("member", v.member.as_deref().ok_or_else(denied)?),
                    )
                };
                events::Event {
                    tenant,
                    actor,
                    request: &self.request,
                    action: "audit_export",
                    resource: "",
                    stage,
                    result,
                }
                .insert_with_source(db, &self.source)
            })
            .map_err(|err| {
                if err.is::<Rejected>() {
                    err
                } else {
                    events::unavailable()
                }
            })
    }
    fn fetch(&self, after: i64) -> Result<Vec<Value>> {
        self.control.read(|db| {
            let tx = db.unchecked_transaction()?;
            self.check(&tx)?;
            self.snap.rows(&tx, after, BATCH)
        })
    }
    fn preflight(&mut self) -> Result<()> {
        let (mut after, mut size, mut count) = (0, 0, 0);
        loop {
            let rows = self
                .fetch(after)
                .inspect_err(|e| self.denied = access_error(e))?;
            size += csv(&rows, after == 0, self.snap.viewer.platform).len();
            count += rows.len();
            if count > 100000 || size > 64 * 1024 * 1024 {
                return Err(large());
            }
            if rows.len() < BATCH {
                return Ok(());
            }
            after = rows[BATCH - 1]["id"].as_i64().unwrap();
        }
    }
    pub(crate) fn next(&mut self) -> Result<Option<String>> {
        let result = self.advance();
        if let Err(e) = &result {
            self.denied = access_error(e)
        }
        result
    }
    fn advance(&mut self) -> Result<Option<String>> {
        if self.done {
            return Ok(None);
        }
        let rows = self.fetch(self.after)?;
        if rows.is_empty() && self.after != 0 {
            self.record("completed", "ok")?;
            self.done = true;
            return Ok(Some(format!(
                "#complete,{},{:x}\n",
                self.count,
                self.hash.clone().finalize()
            )));
        }
        let bytes = csv(&rows, self.after == 0, self.snap.viewer.platform);
        self.after = rows.last().map_or(-1, |r| r["id"].as_i64().unwrap());
        self.count += rows.len();
        self.hash.update(bytes.as_bytes());
        self.control.read(|db| self.check(db))?;
        Ok(Some(bytes))
    }
}
fn access_error(e: &anyhow::Error) -> bool {
    matches!(
        e.downcast_ref::<Rejected>(),
        Some(Rejected(401 | 403, _, _) | Rejected(409, "scope_changed", _))
    )
}
impl Drop for Export {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let v = &self.snap.viewer;
        let (tenant, actor) = if v.platform {
            (None, v.user.clone())
        } else {
            (v.tenant.clone(), v.member.clone().unwrap_or_default())
        };
        events::abort_export(
            self.control.clone(),
            tenant,
            actor,
            self.request.clone(),
            self.source.clone(),
            self.denied,
        );
    }
}

impl Control {
    pub(crate) fn reconcile_exports(&self) -> Result<()> {
        let n=self.write(|db|Ok(db.execute("INSERT INTO audit_logs(tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,stage,source)
        SELECT tenant_id,actor_type,actor_id,request_id,action,resource_id,'failed',?,'aborted',source FROM audit_logs
        WHERE action='audit_export' AND stage='started' AND request_id NOT IN
        (SELECT request_id FROM audit_logs WHERE action='audit_export' AND stage IN ('completed','aborted'))",[now()])?))?;
        if n > 0 {
            eprintln!("企业审计导出中断，已补记 {n} 条")
        }
        Ok(())
    }
    pub(crate) fn purge_audit(&self, cutoff: i64) -> Result<usize> {
        self.write(|db| {
            let n = db.execute(
                "DELETE FROM audit_logs WHERE id IN
                 (SELECT id FROM audit_logs WHERE created_at<? ORDER BY created_at,id LIMIT 1000)",
                [cutoff],
            )?;
            if n > 0 {
                ensure!(
                    db.execute(
                        "UPDATE audit_retention SET generation=generation+1 WHERE id=1",
                        []
                    )? == 1,
                    "缺少审计清理代"
                );
            }
            Ok(n)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_keeps_cutoff_and_orders_equal_timestamps_by_id() -> Result<()> {
        let root = tempfile::tempdir()?;
        let data = root.path().join("data");
        Control::initialize_with_admin(&data, "owner", "fixture-password", "fixture", None, true)?;
        let control = Control::open(&data)?;
        let db = Connection::open(data.join("control.sqlite"))?;
        let cutoff = now() - 90 * 86400;
        db.execute(
            "WITH RECURSIVE seq(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM seq WHERE x<1003)
             INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at)
             SELECT 'unknown','fixture',x,'retention','',
                    CASE WHEN x<=1001 THEN ?1-1 WHEN x=1002 THEN ?1 ELSE ?1+1 END FROM seq",
            [cutoff],
        )?;
        let remaining = || {
            db.query_row(
                "SELECT group_concat(request_id, ',') FROM
                 (SELECT request_id FROM audit_logs WHERE action='retention' ORDER BY id)",
                [],
                |r| r.get::<_, String>(0),
            )
        };
        let before = generation(&db)?;
        assert_eq!(control.purge_audit(cutoff)?, 1000);
        assert_eq!(remaining()?, "1001,1002,1003");
        assert_eq!(control.purge_audit(cutoff)?, 1);
        assert_eq!(control.purge_audit(cutoff)?, 0);
        assert_eq!(remaining()?, "1002,1003");
        assert_eq!(generation(&db)?, before + 2);
        Ok(())
    }

    #[test]
    fn interrupt_after_fifty_thousand() -> Result<()> {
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
        let c = Arc::new(Control::open(&data)?);
        let gate = Arc::new(attempts::Gate::default());
        let token = c.login(gate.begin("owner")?, "fixture-password", &id(), None, crate::enterprise::control::DEFAULT_SESSION_SECONDS)?;
        let s = c.session(&token)?;
        c.switch(&s, &tenant, s.scope_version)?;
        let s = c.session(&token)?;
        let db = Connection::open(data.join("control.sqlite"))?;
        db.execute("WITH RECURSIVE seq(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM seq WHERE x<50500)
        INSERT INTO audit_logs(tenant_id,actor_type,actor_id,request_id,action,resource_id,created_at)
        SELECT ?,'member','a',x,'test','b',? FROM seq",params![tenant,now()])?;
        let cache = Snapshots::default();
        let page = || {
            cache.query(
                c.clone(),
                &s,
                None,
                "cap",
                "limit=1",
                CancellationToken::new(),
            )
        };
        for _ in 0..1024 {
            page()?;
        }
        let err = page().err().unwrap();
        assert_eq!(
            err.downcast_ref::<attempts::Limit>(),
            Some(&attempts::Limit::Busy)
        );
        for snap in cache.0.lock().unwrap().values_mut() {
            snap.expires = Instant::now()
        }
        page()?;
        assert_eq!(cache.0.lock().unwrap().len(), 1);
        for cause in ["demote", "purge", "disconnect", "timeout", "commit"] {
            let stop = CancellationToken::new();
            let query = |raw: &str| {
                cache.query(
                    c.clone(),
                    &s,
                    Some((&tenant, s.scope_version)),
                    cause,
                    raw,
                    stop.clone(),
                )
            };
            let Output::Page(page) = query("action=test")? else {
                panic!()
            };
            let raw = format!(
                "action=test&snapshot_id={}&snapshot_max_id={}&format=csv",
                page["snapshot_id"].as_str().unwrap(),
                page["snapshot_max_id"]
            );
            let Output::Csv(mut stream) = query(&raw)? else {
                panic!()
            };
            for _ in 0..100 {
                assert!(stream.next()?.is_some())
            }
            assert_eq!(stream.count, 50000);
            match cause {
                "demote" => db.execute_batch("UPDATE tenant_members SET role='member'")?,
                "disconnect" => stop.cancel(),
                "timeout" => stream.deadline = Instant::now(),
                "purge" => {
                    let before = generation(&db)?;
                    db.execute_batch("WITH RECURSIVE seq(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM seq WHERE x<1001)
                    INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at)
                    SELECT 'unknown','unknown',x,'old','',0 FROM seq")?;
                    let cutoff = now() - 90 * 86400;
                    assert_eq!(c.purge_audit(cutoff)?, 1000);
                    assert_eq!(c.purge_audit(cutoff)?, 1);
                    assert_eq!(generation(&db)?, before + 2);
                }
                _ => {
                    db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON audit_logs WHEN NEW.stage='completed' BEGIN SELECT RAISE(ABORT,'fault'); END")?;
                    assert!(!stream.next()?.unwrap().contains("#complete"));
                }
            }
            assert!(stream.next().is_err());
            drop(stream);
            let stages:String=db.query_row("SELECT group_concat(stage||'/'||result) FROM (SELECT stage,result FROM audit_logs WHERE request_id=? ORDER BY id)",[cause],|r|r.get(0))?;
            assert_eq!(
                stages,
                if cause == "demote" {
                    "started/ok,aborted/denied"
                } else {
                    "started/ok,aborted/failed"
                }
            );
            db.execute_batch(
                "UPDATE tenant_members SET role='owner'; DROP TRIGGER IF EXISTS fail",
            )?;
        }
        db.execute_batch("INSERT INTO audit_logs(actor_type,actor_id,request_id,action,resource_id,created_at,stage) VALUES('user','x','crash','audit_export','',0,'started')")?;
        c.reconcile_exports()?;
        c.reconcile_exports()?;
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM audit_logs WHERE request_id='crash' AND stage='aborted'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        Ok(())
    }
}
