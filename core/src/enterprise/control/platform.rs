use super::*;
use serde_json::{json, Value};

fn admin(db: &Connection, session: &Session) -> Result<Session> {
    let active = auth(db, &session.digest)?;
    if !active.is_system_admin {
        return Err(denied());
    }
    Ok(active)
}

fn audit_user(
    db: &Connection,
    actor: &str,
    request: &str,
    action: &str,
    resource: &str,
) -> Result<()> {
    events::Event {
        tenant: None, actor: ("user",actor), request, action, resource,
        stage: "completed", result: "ok",
    }.insert(db)
}

pub(super) fn protect_last_admin(db: &Connection, user: &str) -> Result<()> {
    let last: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id=?1 AND enabled=1 AND is_system_admin=1)
         AND (SELECT COUNT(*) FROM users WHERE enabled=1 AND is_system_admin=1)=1",
        [user],
        |row| row.get(0),
    )?;
    if last {
        return Err(Rejected(409, "last_system_admin", "须先开通另一位系统管理员").into());
    }
    Ok(())
}

impl Control {
    pub(crate) fn platform_network(&self, session: &Session) -> Result<Value> {
        self.read(|db| {
            admin(db, session)?;
            let allow: bool = db.query_row("SELECT allow_lan_api FROM enterprise_network_policy WHERE id=1", [], |r| r.get(0))?;
            Ok(json!({"allow_lan_api":allow}))
        })
    }

    pub(crate) fn platform_set_network(&self, session: &Session, allow: bool, request: &str) -> Result<()> {
        self.write(|db| {
            let actor = admin(db, session)?;
            let previous: bool = db.query_row("SELECT allow_lan_api FROM enterprise_network_policy WHERE id=1", [], |r| r.get(0))?;
            if previous == allow { return Ok(()); }
            db.execute("UPDATE enterprise_network_policy SET allow_lan_api=? WHERE id=1", [allow])?;
            db.execute("UPDATE enterprise_online_jobs SET scope_version=scope_version+1 WHERE requires_lan=1",[])?;
            // Invalidate active tenant requests so a just-revoked network rule
            // is also noticed by previews and in-flight connector work.
            db.execute("UPDATE tenants SET acl_version=acl_version+1", [])?;
            audit_user(db, &actor.user_id, request, if allow {"lan_api_enabled"} else {"lan_api_disabled"}, "network_policy")
        })
    }

    /// A deployment operator explicitly grants or revokes platform authority.
    pub fn set_system_admin(&self, login: &str, enabled: bool) -> Result<()> {
        self.write(|db| {
            let (user, active, current): (String, bool, bool) = db
                .query_row(
                    "SELECT id,enabled,is_system_admin FROM users WHERE login_key=?",
                    [name(login)?.to_lowercase()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?
                .ok_or_else(missing)?;
            if enabled && !active {
                return Err(Rejected(409, "account_disabled", "请先启用该账号").into());
            }
            if current == enabled {
                return Ok(());
            }
            if !enabled {
                protect_last_admin(db, &user)?;
            }
            db.execute(
                "UPDATE users SET is_system_admin=?,session_version=session_version+1 WHERE id=?",
                params![enabled, user],
            )?;
            db.execute("DELETE FROM sessions WHERE user_id=?", [&user])?;
            audit(
                db,
                None,
                None,
                &id(),
                if enabled {
                    "system_admin_granted"
                } else {
                    "system_admin_revoked"
                },
                &user,
            )
        })
    }

    pub(crate) fn platform_users(&self, session: &Session) -> Result<Value> {
        self.read(|db| {
            admin(db, session)?;
            let mut stmt = db.prepare(
                "SELECT id,login,enabled,is_system_admin,session_version FROM users ORDER BY login_key,id",
            )?;
            let users = stmt
                .query_map([], |row| {
                    Ok(json!({
                        "id":row.get::<_,String>(0)?, "login":row.get::<_,String>(1)?,
                        "enabled":row.get::<_,bool>(2)?, "is_system_admin":row.get::<_,bool>(3)?, "session_version":row.get::<_,i64>(4)?
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!(users))
        })
    }

    pub(crate) fn platform_tenants(&self, session: &Session) -> Result<Value> {
        self.read(|db| {
            admin(db, session)?;
            let mut stmt = db.prepare("SELECT t.id,t.name,t.state,u.login FROM tenants t
                LEFT JOIN tenant_members m ON m.tenant_id=t.id AND m.role='owner' AND m.state='active'
                LEFT JOIN users u ON u.id=m.user_id ORDER BY t.name,t.id")?;
            let tenants = stmt.query_map([], |row| Ok(json!({
                "id":row.get::<_,String>(0)?, "name":row.get::<_,String>(1)?,
                "state":row.get::<_,String>(2)?, "owner":row.get::<_,Option<String>>(3)?
            })))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!(tenants))
        })
    }

    pub(crate) fn platform_add_user(
        &self,
        session: &Session,
        login: &str,
        password: &str,
        request: &str,
    ) -> Result<String> {
        self.read(|db| admin(db, session).map(|_| ()))?;
        let login = name(login)?;
        let hash = password_hash(password)?;
        let user = id();
        self.write(|db| {
            let actor = admin(db, session)?;
            let exists: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM users WHERE login_key=?)",
                [login.to_lowercase()],
                |row| row.get(0),
            )?;
            if exists {
                return Err(conflict());
            }
            db.execute(
                "INSERT INTO users(id,login,login_key,password_hash) VALUES(?,?,?,?)",
                params![user, login, login.to_lowercase(), hash],
            )?;
            audit_user(db, &actor.user_id, request, "user_created", &user)?;
            Ok(user)
        })
    }

    pub(crate) fn platform_set_user_enabled(
        &self,
        session: &Session,
        login: &str,
        enabled: bool,
        request: &str,
    ) -> Result<()> {
        self.write(|db| {
            let actor = admin(db, session)?;
            let (user, current): (String, bool) = db
                .query_row(
                    "SELECT id,enabled FROM users WHERE login_key=?",
                    [name(login)?.to_lowercase()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .ok_or_else(missing)?;
            if enabled == current {
                return Ok(());
            }
            if !enabled {
                protect_last_admin(db, &user)?;
            }
            db.execute(
                "UPDATE users SET enabled=?,session_version=session_version+1 WHERE id=?",
                params![enabled, user],
            )?;
            if !enabled {
                passwords::secure(db,&user)?;
            }
            let tenants = db
                .prepare(
                    "SELECT DISTINCT t.id FROM tenants t JOIN tenant_members m
                ON m.tenant_id=t.id WHERE m.user_id=? AND t.state='active'",
                )?
                .query_map([&user], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for tenant in tenants {
                require_governance(db, &tenant)?;
                bump_acl(db, &tenant)?;
            }
            db.execute("DELETE FROM sessions WHERE user_id=?", [&user])?;
            audit_user(
                db,
                &actor.user_id,
                request,
                if enabled {
                    "user_unfrozen"
                } else {
                    "user_frozen"
                },
                &user,
            )
        })
    }

    pub(crate) fn platform_create_tenant(
        &self,
        session: &Session,
        tenant: Uuid,
        label: &str,
        owner: &str,
        request: &str,
    ) -> Result<()> {
        let tenant = tenant.to_string();
        let label = name(label)?;
        self.write(|db| {
            let actor = admin(db, session)?;
            let user = enabled_user(db, owner)?;
            let existing = db.query_row("SELECT t.name,m.user_id,t.state FROM tenants t
                LEFT JOIN tenant_members m ON m.tenant_id=t.id AND m.role='owner' AND m.state='active'
                WHERE t.id=?", [&tenant], |row| Ok((row.get::<_,String>(0)?,row.get::<_,Option<String>>(1)?,row.get::<_,String>(2)?))).optional()?;
            if let Some((name, owner_id, state)) = existing {
                if name != label || owner_id.as_deref() != Some(&user) || state == "paused" { return Err(conflict()); }
                return Ok(());
            }
            Self::new_tenant(db, &tenant, label, &user)?;
            audit_user(db, &actor.user_id, request, "tenant_created", &tenant)
        })?;
        self.provision(&tenant)
    }

    pub(crate) fn platform_set_tenant_enabled(
        &self,
        session: &Session,
        tenant: &str,
        enabled: bool,
        request: &str,
    ) -> Result<()> {
        let tenant = Uuid::parse_str(tenant).map_err(|_| invalid())?.to_string();
        self.write(|db| {
            let actor = admin(db, session)?;
            let state: String = db
                .query_row("SELECT state FROM tenants WHERE id=?", [&tenant], |row| {
                    row.get(0)
                })
                .optional()?
                .ok_or_else(missing)?;
            let next = if enabled { "active" } else { "paused" };
            if state == next {
                return Ok(());
            }
            if !matches!(state.as_str(), "active" | "paused") {
                return Err(conflict());
            }
            if enabled {
                require_governance(db, &tenant)?;
            }
            db.execute(
                "UPDATE tenants SET state=?,acl_version=acl_version+1 WHERE id=?",
                params![next, tenant],
            )?;
            if !enabled {jobs::stop_for(db,&tenant,None,"tenant")?;}
            else {db.execute("UPDATE enterprise_online_jobs SET scope_version=scope_version+1 WHERE tenant_id=?",[&tenant])?;}
            clear_tenant_sessions(db, &tenant)?;
            audit_user(
                db,
                &actor.user_id,
                request,
                if enabled {
                    "tenant_resumed"
                } else {
                    "tenant_paused"
                },
                &tenant,
            )
        })
    }
}
