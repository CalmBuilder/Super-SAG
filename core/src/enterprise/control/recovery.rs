//! Emergency account suspension and explicit, versioned recovery of a paused department.
use super::*;
use std::collections::BTreeMap;

pub(super) const MISSING_MANAGERS: &str =
    "SELECT f.id,f.state FROM folders f WHERE f.tenant_id=? AND f.state IN ('active','pending')
     AND f.permission_mode='custom' AND NOT EXISTS(
        SELECT 1 FROM folder_permissions p JOIN tenant_members m
        ON m.tenant_id=p.tenant_id AND m.id=p.member_id JOIN users u ON u.id=m.user_id
        WHERE p.folder_id=f.id AND p.tenant_id=f.tenant_id AND p.principal='user'
        AND p.level=3 AND m.state='active' AND u.enabled=1) ORDER BY f.id";

// A paused department may have an outstanding recovery preview. Invited and
// ended identities cannot exercise authority or be selected as successors.
pub(super) fn departments(db: &Connection, user: &str) -> Result<Vec<(String, String)>> {
    let mut stmt = db.prepare(
        "SELECT t.id,t.state FROM tenants t JOIN tenant_members m ON m.tenant_id=t.id
         WHERE m.user_id=? AND m.state='active' AND t.state IN ('active','paused') ORDER BY t.id",
    )?;
    let rows = stmt
        .query_map([user], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[derive(Serialize)]
struct Owner {
    member_id: String,
    login: String,
    valid: bool,
}

#[derive(Serialize)]
struct Vacancy {
    folder_id: String,
    state: String,
}

#[derive(Serialize)]
struct Candidate {
    member_id: String,
    login: String,
}

fn paused_version(db: &Connection, tenant: &str) -> Result<i64> {
    let (state, version): (String, i64) = db
        .query_row(
            "SELECT state,acl_version FROM tenants WHERE id=?",
            [tenant],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(missing)?;
    ensure!(state == "paused", "只能接管已暂停的部门");
    Ok(version)
}

fn current_owner(db: &Connection, tenant: &str) -> Result<Option<Owner>> {
    Ok(db
        .query_row(
            "SELECT m.id,u.login,u.enabled FROM tenant_members m JOIN users u ON u.id=m.user_id
         WHERE m.tenant_id=? AND m.state='active' AND m.role='owner'",
            [tenant],
            |r| {
                Ok(Owner {
                    member_id: r.get(0)?,
                    login: r.get(1)?,
                    valid: r.get(2)?,
                })
            },
        )
        .optional()?)
}

fn vacancies(db: &Connection, tenant: &str) -> Result<Vec<Vacancy>> {
    let mut stmt = db.prepare(MISSING_MANAGERS)?;
    let rows = stmt
        .query_map([tenant], |r| {
            Ok(Vacancy {
                folder_id: r.get(0)?,
                state: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

// A single operation can affect several resources. Keep the operator and
// request ID constant, including for the independent record after rollback.
struct Operation {
    actor: String,
    request: String,
}
impl Operation {
    fn new() -> Self {
        #[cfg(target_os = "linux")]
        let actor = format!("uid:{}", unsafe { libc::geteuid() });
        #[cfg(not(target_os = "linux"))]
        let actor = "local".to_owned();
        Self {
            actor,
            request: id(),
        }
    }

    fn record(
        &self,
        db: &Connection,
        tenant: Option<&str>,
        action: &str,
        resource: &str,
    ) -> Result<()> {
        events::Event {
            actor: ("deployment", &self.actor),
            request: &self.request,
            tenant,
            action,
            resource,
            stage: "completed",
            result: "ok",
        }
        .insert(db)
    }

    fn finish<T>(
        &self,
        control: &Control,
        action: &str,
        resource: &str,
        result: Result<T>,
    ) -> Result<T> {
        if let Err(error) = &result {
            let denied = error.downcast_ref::<Rejected>().is_some_and(|r| r.0 < 500);
            let event = events::Event {
                actor: ("deployment", &self.actor),
                request: &self.request,
                tenant: None,
                action,
                resource,
                stage: if denied { "authorization" } else { "aborted" },
                result: if denied { "denied" } else { "failed" },
            };
            let deadline = std::time::Instant::now() + Duration::from_secs(1);
            if events::bounded_write(control, &event, "", deadline).is_err() {
                events::lost();
            }
        }
        result
    }
}

impl Control {
    pub fn set_user_enabled(&self, login: &str, enabled: bool) -> Result<Vec<String>> {
        let op = Operation::new();
        let action = if enabled {
            "user_unfrozen"
        } else {
            "user_frozen"
        };
        let mut user = String::new();
        let result=self.write(|db| {
            user=db.query_row("SELECT id FROM users WHERE login_key=?", [name(login)?.to_lowercase()],
                |r| r.get(0)).optional()?.ok_or_else(missing)?;
            if !enabled { platform::protect_last_admin(db,&user)?; }
            if db.execute("UPDATE users SET enabled=?,session_version=session_version+1 WHERE id=? AND enabled<>?",
                params![enabled,user,enabled])? == 0 {return Ok(Vec::new());}
            db.execute("DELETE FROM sessions WHERE user_id=?", [&user])?;
            if !enabled { passwords::secure(db,&user)?; }
            let mut paused=Vec::new();
            for (tid,state) in departments(db,&user)? {
                bump_acl(db,&tid)?;
                if state=="paused" { continue; }
                if let Err(error)=require_governance(db,&tid) {
                    if enabled || !matches!(error.downcast_ref::<Rejected>(), Some(Rejected(409,"owner_required"|"manager_required",_))) {
                        return Err(error);
                    }
                    db.execute("UPDATE tenants SET state='paused' WHERE id=?", [&tid])?;
                    jobs::stop_for(db,&tid,None,"tenant")?;
                    clear_tenant_sessions(db,&tid)?;
                    op.record(db,Some(&tid),"tenant_paused",&tid)?;
                    paused.push(tid);
                }
            }
            op.record(db,None,action,&user)?;
            Ok(paused)
        });
        op.finish(self, action, &user, result)
    }

    pub fn recovery_preview(&self, tenant: Uuid) -> Result<serde_json::Value> {
        let tid = tenant.to_string();
        self.read(|db| {
            let tx = db.unchecked_transaction()?;
            let version = paused_version(&tx,&tid)?;
            let mut stmt = tx.prepare(
                "SELECT m.id,u.login FROM tenant_members m JOIN users u ON u.id=m.user_id
                 WHERE m.tenant_id=? AND m.state='active' AND u.enabled=1 ORDER BY u.login_key,m.id",
            )?;
            let candidates:Vec<Candidate> = stmt.query_map([&tid], |r| Ok(Candidate {
                member_id:r.get(0)?,login:r.get(1)?,
            }))?.collect::<rusqlite::Result<_>>()?;
            Ok(serde_json::json!({
                "tenant_id":tid, "acl_version":version, "owner":current_owner(&tx,&tid)?,
                "missing_managers":vacancies(&tx,&tid)?, "candidates":candidates
            }))
        })
    }

    pub fn recover_tenant(
        &self,
        tenant: Uuid,
        acl_version: i64,
        owner: &str,
        managers: &[(Uuid, String)],
    ) -> Result<()> {
        let tid = tenant.to_string();
        let op = Operation::new();
        let result = self.write(|db| {
            check_version(paused_version(db, &tid)?, Some(acl_version))?;
            let current = current_owner(db, &tid)?;
            let successor = active_member_for(db, &tid, owner)?;
            let transfer = !current.as_ref().is_some_and(|old| old.valid);
            if !transfer
                && !current
                    .as_ref()
                    .is_some_and(|old| old.member_id == successor)
            {
                return Err(denied());
            }
            let gaps = vacancies(db, &tid)?;
            ensure!(
                transfer || !gaps.is_empty(),
                "管理职责完整，请在租户管理中恢复部门"
            );
            let mut assigned = BTreeMap::new();
            for (folder, login) in managers {
                if assigned
                    .insert(folder.to_string(), active_member_for(db, &tid, login)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            if assigned.len() != gaps.len()
                || gaps
                    .iter()
                    .any(|gap| !assigned.contains_key(&gap.folder_id))
            {
                return Err(Rejected(
                    409,
                    "manager_required",
                    "请为预览中每个缺少管理人的目录各指定一次接管人",
                )
                .into());
            }

            if transfer {
                if let Some(old) = current {
                    db.execute(
                        "UPDATE tenant_members SET role='member' WHERE tenant_id=? AND id=?",
                        params![tid, old.member_id],
                    )?;
                    jobs::stop_for(db, &tid, Some(&old.member_id), "role")?;
                    op.record(db, Some(&tid), "member", &old.member_id)?;
                }
                db.execute(
                    "UPDATE tenant_members SET role='owner' WHERE tenant_id=? AND id=?",
                    params![tid, successor],
                )?;
                op.record(db, Some(&tid), "owner", &successor)?;
            }
            for (folder, member) in assigned {
                // The exact-set check above proved that every direct manager
                // on this folder is invalid in this same write transaction.
                let mut stmt = db.prepare(
                    "DELETE FROM folder_permissions WHERE tenant_id=? AND folder_id=?
                     AND principal='user' AND level=3 RETURNING member_id",
                )?;
                let removed = stmt
                    .query_map(params![tid, folder], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                db.execute(
                    "INSERT INTO folder_permissions(tenant_id,folder_id,principal,member_id,level)
                     VALUES(?,?,'user',?,3) ON CONFLICT DO UPDATE SET level=3",
                    params![tid, folder, member],
                )?;
                op.record(db, Some(&tid), "directory_manager_recovered", &folder)?;
                for prior in removed {
                    op.record(db, Some(&tid), "folder_acl_changed", &prior)?;
                }
                op.record(db, Some(&tid), "folder_acl_changed", &member)?;
            }
            require_governance(db, &tid)?;
            clear_tenant_sessions(db, &tid)?;
            db.execute(
                "UPDATE enterprise_online_jobs SET scope_version=scope_version+1 WHERE tenant_id=?",
                [&tid],
            )?;
            db.execute(
                "UPDATE tenants SET state='active',acl_version=acl_version+1 WHERE id=?",
                [&tid],
            )?;
            op.record(db, Some(&tid), "tenant_recovered", &tid)
        });
        op.finish(self, "tenant_recovered", &tid, result)
    }
}
