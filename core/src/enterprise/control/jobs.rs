//! B2. Store the original schedule only once, even if multiple grants lapse.
use super::*;
use serde_json::{json, Value};

pub(crate) fn suspend(db: &Connection, job: &str, reason: &str) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO enterprise_job_suspensions(job_id,was_active,previous_auto_sync)
        SELECT j.id,j.state='active',a.auto_sync FROM enterprise_online_jobs j
        LEFT JOIN enterprise_artifact_jobs a ON a.job_id=j.id WHERE j.id=?",
        [job],
    )?;
    db.execute(
        "INSERT OR IGNORE INTO enterprise_job_stop_reasons(job_id,reason)
        SELECT job_id,CASE WHEN was_active=1 THEN ? ELSE 'manual' END
        FROM enterprise_job_suspensions WHERE job_id=?",
        params![reason, job],
    )?;
    db.execute(
        "UPDATE enterprise_artifact_jobs SET auto_sync=0 WHERE job_id=?",
        [job],
    )?;
    db.execute("UPDATE enterprise_online_jobs SET state='disabled',scope_version=scope_version+1 WHERE id=?",[job])?;
    Ok(())
}

pub(super) fn stop_for(
    db: &Connection,
    tenant: &str,
    member: Option<&str>,
    reason: &str,
) -> Result<()> {
    let ids=db.prepare("SELECT id FROM enterprise_online_jobs WHERE tenant_id=?1 AND (?2 IS NULL OR member_id=?2)")?
        .query_map(params![tenant,member],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        suspend(db, &id, reason)?;
    }
    Ok(())
}

pub(crate) fn ticket(db: &Connection, s: &Scope, id: &str) -> Result<Option<Value>> {
    let version=db.query_row("SELECT j.scope_version FROM enterprise_online_jobs j
        JOIN enterprise_job_suspensions p ON p.job_id=j.id
        WHERE j.id=? AND j.tenant_id=? AND j.member_id=? AND j.user_id=? AND j.state='disabled'
        AND p.was_active=1 AND NOT EXISTS(SELECT 1 FROM enterprise_job_stop_reasons WHERE job_id=j.id AND reason IN ('manual','ended'))",
        params![id,s.tenant_id,s.member_id,s.session.user_id],|r|r.get::<_,i64>(0)).optional()?;
    Ok(version.map(|v| json!({"job_id":id,"scope_version":v})))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Resume {
    pub job_id: String,
    pub scope_version: i64,
}

pub(crate) fn resume(
    db: &Connection,
    s: &Scope,
    input: &Resume,
    request: &str,
    check: impl FnOnce(&str, Option<&str>, bool) -> Result<()>,
) -> Result<Value> {
    let id = &input.job_id;
    let (version,folder,lan,source,auto):(i64,String,bool,Option<String>,Option<bool>)=db.query_row(
        "SELECT j.scope_version,j.folder_id,j.requires_lan,a.source_folder_id,p.previous_auto_sync
        FROM enterprise_online_jobs j LEFT JOIN enterprise_artifact_jobs a ON a.job_id=j.id
        LEFT JOIN enterprise_job_suspensions p ON p.job_id=j.id
        WHERE j.id=? AND j.tenant_id=? AND j.member_id=? AND j.user_id=?",
        params![id,s.tenant_id,s.member_id,s.session.user_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?.ok_or_else(missing)?;
    if version != input.scope_version {
        return Err(conflict());
    }
    if ticket(db, s, id)?.is_none() {
        return Err(denied());
    }
    let reasons = db
        .prepare("SELECT reason FROM enterprise_job_stop_reasons WHERE job_id=?")?
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if reasons.is_empty() {
        return Err(denied());
    }
    for reason in reasons {
        match reason.as_str() {
            "role" => s.administer_members()?,
            "security" | "tenant" | "acl" | "restore" => {} // current session, tenant, folders and credentials checked below
            _ => return Err(denied()),
        }
    }
    if lan
        && !db.query_row(
            "SELECT allow_lan_api FROM enterprise_network_policy WHERE id=1",
            [],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(denied());
    }
    check(&folder, source.as_deref(), lan)?;
    if source.is_some() {
        db.execute(
            "UPDATE enterprise_artifact_jobs SET auto_sync=? WHERE job_id=?",
            params![auto.ok_or_else(denied)?, id],
        )?;
    }
    if db.execute(
        "UPDATE enterprise_online_jobs SET state='active',scope_version=scope_version+1
        WHERE id=? AND state='disabled' AND scope_version=?",
        params![id, version],
    )? != 1
    {
        return Err(conflict());
    }
    db.execute(
        "DELETE FROM enterprise_job_suspensions WHERE job_id=?",
        [id],
    )?;
    audit(
        db,
        Some(&s.tenant_id),
        Some(&s.member_id),
        request,
        "job_resumed",
        id,
    )?;
    Ok(json!({"scope_version":version+1}))
}
