//! The mapping identifies one employee for one application in one department.
//! It never grants a directory, and its external identifier is not an audit label.
use super::*;

fn validate_external(value: &str) -> Result<()> {
    if value.is_empty()
        || value != value.trim()
        || value.chars().count() > 128
        || value.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn list(db: &Connection, actor: &Scope) -> Result<Vec<Value>> {
    if actor.administer_members().is_err() {
        return Ok(vec![]);
    }
    rows(
        db,
        "SELECT json_object('id',r.id,'enabled',e.id,'app',p.id,'name',p.name,
             'external_id',r.external_id,'member_id',m.id,'login',u.login,
             'active',json(CASE WHEN m.state='active' AND u.enabled=1 THEN 'true' ELSE 'false' END))
         FROM access_mappings r JOIN access_enables e ON e.id=r.enabled
         JOIN access_apps p ON p.id=e.app AND p.digest IS NOT NULL
         JOIN tenant_members m ON m.id=r.member AND m.tenant_id=e.tenant
         JOIN users u ON u.id=m.user_id
         WHERE e.tenant=? ORDER BY p.name,r.external_id",
        [&actor.tenant_id],
    )
}

pub(super) fn create(
    db: &Connection,
    actor: &Scope,
    enabled: &str,
    external: &str,
    member: &str,
) -> Result<String> {
    actor.administer_members()?;
    validate_external(external)?;
    if !db.prepare(
        "SELECT 1 FROM access_enables e JOIN access_apps p ON p.id=e.app AND p.digest IS NOT NULL
         JOIN tenant_members m ON m.tenant_id=e.tenant AND m.state='active'
         JOIN users u ON u.id=m.user_id AND u.enabled=1
         WHERE e.tenant=? AND e.id=? AND m.id=?",
    )?.exists(params![actor.tenant_id, enabled, member])? {
        return Err(missing());
    }
    // The first mapping closes the old direct-member route for this enablement.
    // Retain the mode even when an administrator removes the last mapping.
    if db.execute(
        "INSERT OR IGNORE INTO access_mapping_mode(enabled) VALUES(?)",
        [enabled],
    )? == 1
    {
        db.execute("DELETE FROM access_flows WHERE enabled=?", [enabled])?;
    }
    let mapping = id();
    if db.execute(
        "INSERT OR IGNORE INTO access_mappings(id,enabled,external_id,member) VALUES(?,?,?,?)",
        params![mapping, enabled, external, member],
    )? != 1
    {
        return Err(conflict());
    }
    Ok(mapping)
}

fn lookup(db: &Connection, actor: &Scope, mapping: &str) -> Result<(String, String, bool)> {
    actor.administer_members()?;
    db.query_row(
        "SELECT e.id,m.id,m.state='active' AND u.enabled=1
         FROM access_mappings r JOIN access_enables e ON e.id=r.enabled
         JOIN access_apps p ON p.id=e.app AND p.digest IS NOT NULL
         JOIN tenant_members m ON m.id=r.member AND m.tenant_id=e.tenant
         JOIN users u ON u.id=m.user_id WHERE e.tenant=? AND r.id=?",
        params![actor.tenant_id, mapping],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()?
    .ok_or_else(missing)
}

pub(super) fn remove(db: &Connection, actor: &Scope, mapping: &str) -> Result<()> {
    let (enabled, member, _) = lookup(db, actor, mapping)?;
    db.execute(
        "DELETE FROM access_flows WHERE enabled=? AND member=?",
        params![enabled, member],
    )?;
    db.execute("DELETE FROM access_mappings WHERE id=?", [mapping])?;
    Ok(())
}

pub(super) fn diagnose(
    db: &Connection,
    actor: &Scope,
    mapping: &str,
    audience: &str,
) -> Result<Value> {
    let (enabled, member, active) = lookup(db, actor, mapping)?;
    if !matches!(audience, "rest" | "mcp") {
        return Err(invalid());
    }
    let reason = if !active {
        "member_inactive"
    } else if available(db, &enabled, &member, audience, None)?
        .1
        .is_empty()
    {
        "no_permit"
    } else {
        "ready"
    };
    Ok(json!({"mapped":active,"enabled":true,"ready":reason=="ready","reason":reason}))
}

pub(super) fn current(db: &Connection, enabled: &str, member: &str) -> Result<Option<String>> {
    let row: Option<Option<String>> = db
        .query_row(
            "SELECT r.id FROM access_mapping_mode mode
         LEFT JOIN access_mappings r ON r.enabled=mode.enabled AND r.member=?
         WHERE mode.enabled=?",
            params![member, enabled],
            |r| r.get(0),
        )
        .optional()?;
    match row {
        None => Ok(None),
        Some(Some(mapping)) => Ok(Some(mapping)),
        Some(None) => Err(denied()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResolveMapping {
    tenant_id: String,
    external_id: String,
}

pub(crate) fn resolve_mapping(
    c: &Control,
    key: &str,
    input: ResolveMapping,
    req: &str,
) -> Result<Value> {
    c.write(|db| {
        let app = app_id(db, key)?;
        events::identify(req, None, "application", &app, false);
        validate_external(&input.external_id)?;
        quota(db, &app, 0)?;
        let row: Option<(String, String)> = db
            .query_row(
                "SELECT r.id,r.member FROM access_enables e
             JOIN access_mappings r ON r.enabled=e.id
             JOIN tenants t ON t.id=e.tenant AND t.state='active'
             JOIN tenant_members m ON m.tenant_id=e.tenant AND m.id=r.member AND m.state='active'
             JOIN users u ON u.id=m.user_id AND u.enabled=1
             WHERE e.app=? AND e.tenant=? AND r.external_id=?",
                params![app, input.tenant_id, input.external_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        // Unknown, inactive and out-of-scope employees all return the same error.
        // Commit the quota charge even when no result can be disclosed.
        let Some((mapping, member)) = row else {
            return Ok(None);
        };
        audit_app(
            db,
            Some(&input.tenant_id),
            &app,
            req,
            "application_member_resolved",
            &mapping,
        )?;
        Ok(Some(
            json!({"mapping_id":mapping,"tenant_id":input.tenant_id,"member_id":member}),
        ))
    })?
    .ok_or_else(missing)
}
