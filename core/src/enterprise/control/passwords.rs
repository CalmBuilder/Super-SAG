use super::*;
use events::Event;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change {
    old_password: String,
    new_password: String,
    confirm_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reset {
    user_id: String,
    expected_version: i64,
    admin_password: String,
    new_password: String,
    confirm_password: String,
}

pub(crate) enum Operation {
    Change(Change),
    Reset(Reset),
}

struct Account {
    id: String,
    version: i64,
    hash: String,
    enabled: bool,
}
fn account(db: &Connection, user: &str) -> Result<Account> {
    db.query_row(
        "SELECT id,session_version,password_hash,enabled FROM users WHERE id=?",
        [user],
        |r| {
            Ok(Account {
                id: r.get(0)?,
                version: r.get(1)?,
                hash: r.get(2)?,
                enabled: r.get(3)?,
            })
        },
    )
    .optional()?
    .ok_or_else(missing)
}

pub(super) fn secure(db: &Connection, user: &str) -> Result<()> {
    db.execute(
        "UPDATE enterprise_api_keys SET revoked_at=? WHERE user_id=? AND revoked_at IS NULL",
        params![now(), user],
    )?;
    db.execute("INSERT OR IGNORE INTO enterprise_job_suspensions(job_id,was_active,previous_auto_sync)
        SELECT j.id,1,a.auto_sync FROM enterprise_online_jobs j LEFT JOIN enterprise_artifact_jobs a ON a.job_id=j.id
        WHERE j.user_id=? AND j.state='active'",[user])?;
    db.execute("INSERT OR IGNORE INTO enterprise_job_stop_reasons(job_id,reason)
        SELECT j.id,'security' FROM enterprise_online_jobs j JOIN enterprise_job_suspensions s ON s.job_id=j.id
        WHERE j.user_id=? AND s.was_active=1",[user])?;
    db.execute(
        "UPDATE enterprise_artifact_jobs SET auto_sync=0 WHERE job_id IN
        (SELECT id FROM enterprise_online_jobs WHERE user_id=?)",
        [user],
    )?;
    db.execute("UPDATE enterprise_online_jobs SET state='disabled',scope_version=scope_version+1 WHERE user_id=?",[user])?;
    Ok(())
}

fn replace(db: &Connection, target: &Account, hash: &str, reset: bool) -> Result<()> {
    if db.execute(
        "UPDATE users SET password_hash=?,session_version=session_version+1
        WHERE id=? AND session_version=? AND enabled=? AND password_hash=?",
        params![hash, target.id, target.version, target.enabled, target.hash],
    )? != 1
    {
        return Err(conflict());
    }
    db.execute("DELETE FROM sessions WHERE user_id=?", [&target.id])?;
    if reset {
        secure(db, &target.id)?;
    }
    Ok(())
}

impl Control {
    pub(crate) fn change_password(
        &self,
        session: &Session,
        op: Operation,
        attempt: attempts::Attempt,
        request: &str,
    ) -> Result<()> {
        let (target_id, expected, old, new, confirm) = match &op {
            Operation::Change(c) => (
                &session.user_id,
                None,
                &c.old_password,
                &c.new_password,
                &c.confirm_password,
            ),
            Operation::Reset(r) => (
                &r.user_id,
                Some(r.expected_version),
                &r.admin_password,
                &r.new_password,
                &r.confirm_password,
            ),
        };
        let reset = expected.is_some();
        let (actor_hash, target) = self.read(|db| {
            let actor = auth(db, &session.digest)?;
            if reset && (!actor.is_system_admin || actor.user_id == *target_id) {
                return Err(denied());
            }
            let target = account(db, target_id)?;
            events::target(request, &target.id);
            if expected.is_some_and(|v| v != target.version) {
                return Err(conflict());
            }
            Ok((account(db, &actor.user_id)?.hash, target))
        })?;
        if new != confirm || !(8..=1024).contains(&new.len()) || old.len() > 1024 {
            return Err(invalid());
        }
        if !verify(old, &actor_hash) {
            attempt.finish(false);
            return Err(Rejected(403, "reauthentication_failed", "当前口令错误").into());
        }
        let reused = if reset {
            verify(new, &target.hash)
        } else {
            new == old
        };
        if reused {
            return Err(invalid());
        }
        let hash = password_hash(new)?;
        self.write_verified(attempt, |db| {
            let actor = auth(db, &session.digest)?;
            if actor.user_id != session.user_id
                || (reset && (!actor.is_system_admin || actor.user_id == target.id))
            {
                return Err(denied());
            }
            replace(db, &target, &hash, reset)?;
            Event {
                tenant: None,
                actor: ("user", &actor.user_id),
                request,
                action: if reset {
                    "password_reset"
                } else {
                    "password_changed"
                },
                resource: &target.id,
                stage: "completed",
                result: "ok",
            }
            .insert(db)
        })
    }

    pub(crate) fn sessions(&self, session: &Session) -> Result<Value> {
        self.read(|db|{
            let actor=auth(db,&session.digest)?;
            let mut q=db.prepare("SELECT digest=?,expires_at FROM sessions s JOIN users u ON u.id=s.user_id
                WHERE user_id=? AND expires_at>? AND user_version=u.session_version ORDER BY 1 DESC,2 DESC")?;
            let items=q.query_map(params![actor.digest,actor.user_id,now()],|r|Ok(json!({
                "current":r.get::<_,bool>(0)?,"expires_at":r.get::<_,i64>(1)?
            })))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!({"items":items}))
        })
    }

    pub(crate) fn revoke_others(&self, session: &Session, request: &str) -> Result<Value> {
        self.write(|db| {
            let actor = auth(db, &session.digest)?;
            let count = db.execute(
                "DELETE FROM sessions WHERE user_id=? AND digest<>? AND expires_at>?
                AND user_version=(SELECT session_version FROM users WHERE id=?)",
                params![actor.user_id, actor.digest, now(), actor.user_id],
            )?;
            Event {
                tenant: None,
                actor: ("user", &actor.user_id),
                request,
                action: "sessions_revoked",
                resource: &actor.user_id,
                stage: "completed",
                result: "ok",
            }
            .insert(db)?;
            Ok(json!({"revoked_count":count}))
        })
    }

    #[cfg(target_os = "linux")]
    pub fn recover_admin(
        root: &Path,
        login: &str,
        ticket: &str,
        read: impl FnOnce() -> Result<String>,
    ) -> Result<()> {
        ensure!(
            !ticket.is_empty()
                && ticket.len() <= 80
                && ticket
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
            "审批单号无效"
        );
        let guard = crate::enterprise::Maintenance::offline(root)?;
        let data = mode::enterprise_root(root)?;
        let _instance = crate::cli_service::lock_instance(&data)?;
        let control = Self::connect(data, false, guard)?;
        let login = name(login)?.to_lowercase();
        let request = id();
        let actor = format!("uid:{}", unsafe { libc::geteuid() });
        let target = control.read(|db| {
            let uid = db
                .query_row("SELECT id FROM users WHERE login_key=?", [&login], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?;
            uid.map(|id| account(db, &id)).transpose()
        })?;
        let resource = format!(
            "{}:{}",
            target.as_ref().map_or("unknown", |a| a.id.as_str()),
            ticket
        );
        let event = |result| Event {
            tenant: None,
            actor: ("deployment", &actor),
            request: &request,
            action: "password_reset",
            resource: &resource,
            stage: "completed",
            result,
        };
        let eligible = |db: &Connection| -> Result<()> {
            let ok:bool=db.query_row("SELECT COUNT(*)=1 AND MAX(login_key)=? FROM users WHERE enabled=1 AND is_system_admin=1",[&login],|r|r.get(0))?;
            ensure!(ok, "只允许唯一启用的系统管理员恢复口令");
            Ok(())
        };
        let outcome = (|| -> Result<()> {
            control.read(eligible)?;
            let target = target.as_ref().ok_or_else(denied)?;
            let new = read()?;
            ensure!(
                (8..=1024).contains(&new.len()) && !verify(&new, &target.hash),
                "口令长度不符或与当前口令相同"
            );
            let hash = password_hash(&new)?;
            control.write(|tx| {
                eligible(tx)?;
                replace(tx, target, &hash, true)?;
                event("ok").insert(tx)
            })
        })();
        if outcome.is_err() {
            control.write(|tx| event("failed").insert(tx))?;
        }
        outcome
    }
}
