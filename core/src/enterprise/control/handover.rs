//! Read-only department impact. Always resolve the actor and the target in
//! the same SQLite snapshot, including changes made by a separate CLI process.
use super::*;
use serde_json::{json, Value};

#[derive(Default, Serialize)]
struct Counts {
    managed_count: usize,
    sole_count: usize,
    pending_sole_count: usize,
    active_jobs: i64,
    live_keys: i64,
}

#[derive(Serialize)]
struct ManagedFolder {
    folder_id: String,
    name: String,
    sole_manager: bool,
}

#[derive(Serialize)]
struct Department {
    tenant_id: String,
    name: String,
    state: String,
    member_id: String,
    member_state: String,
    role: String,
    #[serde(flatten)]
    counts: Counts,
}

// For a custom folder there is no inheritance, and tenant_all is capped at
// level 2. Only a direct user grant can qualify either manager. The platform
// view passes no viewer and never receives folder identifiers or names.
fn impact(
    db: &Connection,
    tenant: &str,
    member: &str,
    user: &str,
    viewer: Option<&str>,
    at: i64,
) -> Result<(Counts, Vec<ManagedFolder>)> {
    let mut counts = Counts::default();
    let mut folders = Vec::new();
    let mut stmt = db.prepare(
        "SELECT f.state='pending',
            NOT EXISTS (
                SELECT 1 FROM folder_permissions p
                JOIN tenant_members m ON m.tenant_id=p.tenant_id AND m.id=p.member_id
                JOIN users u ON u.id=m.user_id
                WHERE p.tenant_id=f.tenant_id AND p.folder_id=f.id AND p.principal='user'
                AND p.level=3 AND p.member_id<>?2 AND m.state='active' AND u.enabled=1
            ),
            visible.folder_id, CASE WHEN visible.folder_id IS NOT NULL THEN f.name END
         FROM folders f
         JOIN folder_permissions target ON target.tenant_id=f.tenant_id AND target.folder_id=f.id
            AND target.principal='user' AND target.member_id=?2 AND target.level=3
         LEFT JOIN folder_permissions visible ON visible.tenant_id=f.tenant_id AND visible.folder_id=f.id
            AND visible.principal='user' AND visible.member_id=?3 AND visible.level=3 AND f.state='active'
         WHERE f.tenant_id=?1 AND f.state IN ('active','pending') AND f.permission_mode='custom'
         ORDER BY f.id")?;
    let mut rows = stmt.query(params![tenant, member, viewer])?;
    while let Some(row) = rows.next()? {
        let pending: bool = row.get(0)?;
        let sole_manager: bool = row.get(1)?;
        counts.managed_count += 1;
        counts.sole_count += usize::from(sole_manager);
        counts.pending_sole_count += usize::from(pending && sole_manager);
        if let Some(folder_id) = row.get(2)? {
            folders.push(ManagedFolder {
                folder_id,
                name: row.get(3)?,
                sole_manager,
            });
        }
    }
    // Agent details reference the same job ID. Do not count that row twice.
    counts.active_jobs = db.query_row(
        "SELECT count(*) FROM enterprise_online_jobs WHERE tenant_id=? AND member_id=? AND state='active'",
        params![tenant,member], |r| r.get(0))?;
    counts.live_keys = db.query_row(
        "SELECT count(*) FROM enterprise_api_keys WHERE user_id=? AND tenant_id=? AND member_id=?
            AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at>?)",
        params![user, tenant, member, at],
        |r| r.get(0),
    )?;
    Ok((counts, folders))
}

impl Control {
    pub(crate) fn member_handover(&self, caller: &Scope, member: &str) -> Result<Value> {
        self.read_browser_snapshot(caller, |db, actor| {
            let (user,role,state,enabled):(String,String,String,bool)=db.query_row(
                "SELECT m.user_id,m.role,m.state,u.enabled FROM tenant_members m
                 JOIN users u ON u.id=m.user_id WHERE m.tenant_id=? AND m.id=? AND m.state<>'ended'",
                params![actor.tenant_id,member], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))
            ).optional()?.ok_or_else(missing)?;
            if member != actor.member_id && actor.role!="owner" && !(actor.role=="admin" && role=="member") {
                return Err(missing());
            }
            let (counts,folders) = if state=="active" {
                impact(db,&actor.tenant_id,member,&user,Some(&actor.member_id),now())?
            } else { Default::default() };
            let mut value = json!(counts);
            value["member_id"]=json!(member);
            value["role"]=json!(role);
            value["state"]=json!(state);
            value["enabled"]=json!(enabled);
            value["acl_version"]=json!(actor.acl_version);
            value["folders"]=json!(folders);
            Ok(value)
        })
    }

    pub(crate) fn platform_handover(&self, session: &Session, user: &str) -> Result<Value> {
        self.read(|db| {
            let tx = db.unchecked_transaction()?;
            platform::admin(&tx, session)?;
            let (enabled, is_admin, version): (bool, bool, i64) = tx
                .query_row(
                    "SELECT enabled,is_system_admin,session_version FROM users WHERE id=?",
                    [user],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
                .ok_or_else(missing)?;
            let mut stmt = tx.prepare(
                "SELECT t.id,t.name,t.state,m.id,m.state,m.role FROM tenant_members m
                 JOIN tenants t ON t.id=m.tenant_id WHERE m.user_id=? AND m.state<>'ended'
                 ORDER BY t.name,t.id",
            )?;
            let mut rows = stmt.query([user])?;
            let at = now();
            let mut departments = Vec::new();
            while let Some(row) = rows.next()? {
                let tenant_id: String = row.get(0)?;
                let member_id: String = row.get(3)?;
                let member_state: String = row.get(4)?;
                let counts = if member_state == "active" {
                    impact(&tx, &tenant_id, &member_id, user, None, at)?.0
                } else {
                    Counts::default()
                };
                departments.push(Department {
                    tenant_id,
                    name: row.get(1)?,
                    state: row.get(2)?,
                    member_id,
                    member_state,
                    role: row.get(5)?,
                    counts,
                });
            }
            Ok(
                json!({"user_id":user,"enabled":enabled,"is_system_admin":is_admin,
                "session_version":version,"departments":departments}),
            )
        })
    }
}
