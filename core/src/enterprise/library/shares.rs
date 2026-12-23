// Control-plane records only. No recipient file access is granted by this module.
use super::*;
use serde_json::{json, Value};

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ShareChange {
    Apply {
        operation_id: Uuid,
        organization_id: Uuid,
        folder_id: Uuid,
        acl_version: i64,
        organization_version: i64,
    },
    Confirm {
        operation_id: Uuid,
        share_id: Uuid,
        version: i64,
        acl_version: i64,
        organization_version: i64,
        folder_ids: Vec<Uuid>,
        recipient_ids: Vec<Uuid>,
        #[serde(default, skip_serializing_if="Vec::is_empty")]
        models: Vec<super::shared::Destination>,
    },
    Revoke {
        operation_id: Uuid,
        share_id: Uuid,
        version: i64,
        acl_version: i64,
        organization_version: i64,
    },
}

struct Share {
    id: String,
    organization: String,
    source: String,
    connection: String,
    folder: String,
    requester: String,
    state: String,
    version: i64,
}

const SELECT: &str = "SELECT id,organization_id,source_tenant_id,source_membership_id,
    folder_id,requested_by,state,version FROM folder_shares";

impl Share {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            organization: row.get(1)?,
            source: row.get(2)?,
            connection: row.get(3)?,
            folder: row.get(4)?,
            requester: row.get(5)?,
            state: row.get(6)?,
            version: row.get(7)?,
        })
    }

    fn manageable(&self, actor: &Scope, tree: &Tree, org_admin: bool) -> bool {
        if actor.tenant_id == self.source {
            actor.administer_members().is_ok() || tree.permit(&self.folder, 3).is_ok()
        } else {
            org_admin && actor.administer_members().is_ok()
        }
    }
}

// Bind each action to the current department relationship, not just a matching tenant name or ID.
fn membership(db: &Connection, actor: &Scope, org: &str) -> Result<(String, String, i64)> {
    db.query_row(
        "SELECT m.id,m.role,o.version FROM organization_tenant_members m
         JOIN organizations o ON o.id=m.organization_id WHERE m.tenant_id=? AND m.organization_id=?",
        params![actor.tenant_id, org], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    ).optional()?.ok_or_else(control::missing)
}

impl Library {
    pub(crate) fn folder_shares(
        &self,
        control: &Control,
        caller: &Scope,
        org: &str,
    ) -> Result<Value> {
        control.read_browser_snapshot(caller, |db, actor| {
            let (_, role, version) = membership(db, actor, org)?;
            let tree = Tree::load(db, actor)?;
            let mut items = Vec::new();
            let mut stmt = db.prepare(&format!(
                "{SELECT} WHERE organization_id=? AND state!='revoked' ORDER BY created_at,id"
            ))?;
            for item in stmt.query_map([org], Share::read)? {
                let share = item?;
                if !share.manageable(actor, &tree, role == "admin") {
                    continue;
                }
                let mut row = json!({"share_id":share.id,"source_tenant_id":share.source,
                                     "version":share.version,"state":share.state});
                // Withdrawal rights alone do not disclose any source directory details.
                if actor.tenant_id == share.source && tree.permit(&share.folder, 3).is_ok() {
                    row["folder_id"] = json!(share.folder);
                    if actor.administer_members().is_ok() {
                        row["requested_by"] = json!(share.requester);
                    }
                    if share.state == "active" {
                        if actor.administer_members().is_ok(){
                            let policy:String=db.query_row("SELECT model_policy FROM folder_shares WHERE id=?",[&share.id],|r|r.get(0))?;
                            row["models"]=serde_json::from_str(&policy)?;
                        }
                        let mut scope = db.prepare("SELECT folder_id FROM folder_share_scope WHERE share_id=? ORDER BY folder_id")?;
                        let allowed = scope.query_map([&share.id], |r|r.get::<_,String>(0))?
                            .collect::<rusqlite::Result<Vec<_>>>()?;
                        row["folder_ids"] = json!(allowed);
                    }
                }
                items.push(row);
            }
            Ok(json!({"acl_version":actor.acl_version,"organization_version":version,"shares":items}))
        })
    }

    pub(crate) fn change_share(
        &self,
        control: &Control,
        caller: &Scope,
        input: ShareChange,
        request: &str,
    ) -> Result<Value> {
        if caller.api_key_id.is_some() || caller.session.digest.starts_with("online:") {
            return Err(control::denied());
        }
        control.write(|db| {
            let actor = control::scope(
                db,
                &caller.session.digest,
                &caller.tenant_id,
                caller.session.scope_version,
            )?;
            change(db, &actor, input, request)
        })
    }
}

fn change(db: &Connection, actor: &Scope, input: ShareChange, request: &str) -> Result<Value> {
    use ShareChange::*;
    let signature = control::digest(&serde_json::to_string(&input)?);
    let (operation, acl, org_version) = match &input {
        Apply {
            operation_id,
            acl_version,
            organization_version,
            ..
        }
        | Confirm {
            operation_id,
            acl_version,
            organization_version,
            ..
        }
        | Revoke {
            operation_id,
            acl_version,
            organization_version,
            ..
        } => (
            operation_id.to_string(),
            *acl_version,
            *organization_version,
        ),
    };
    // Only this member may replay their immutable receipt, even after ACL changes.
    let previous = db.query_row(
                "SELECT tenant_id,member_id,signature,share_id,result_version FROM folder_share_operations
                 WHERE operation_id=?", [&operation], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,i64>(4)?))
            ).optional()?;
    if let Some((tenant, member, prior, id, version)) = previous {
        if tenant != actor.tenant_id || member != actor.member_id || prior != signature {
            return Err(control::conflict());
        }
        return Ok(json!({"share_id":id,"version":version}));
    }
    control::check_version(actor.acl_version, Some(acl))?;
    let tree = Tree::load(db, actor)?;
    let (id, version) = match &input {
        Apply {
            organization_id,
            folder_id,
            ..
        } => {
            let org = organization_id.to_string();
            let folder = folder_id.to_string();
            tree.permit(&folder, 3)?;
            let (relation, role, current) = membership(db, actor, &org)?;
            if !matches!(role.as_str(), "editor" | "admin") {
                return Err(control::denied());
            }
            control::check_version(current, Some(org_version))?;
            let id = control::id();
            let added = db.execute("INSERT INTO folder_shares(id,organization_id,source_tenant_id,
                        source_membership_id,folder_id,requested_by,state,version,created_at,updated_at)
                        VALUES(?1,?2,?3,?4,?5,?6,'pending',1,?7,?7)
                        ON CONFLICT(organization_id,source_tenant_id,folder_id) WHERE state!='revoked' DO NOTHING",
                        params![id,org,actor.tenant_id,relation,folder,actor.member_id,control::now()])?;
            if added != 1 {
                return Err(control::conflict());
            }
            control::bump_acl(db, &actor.tenant_id)?;
            audit(db, actor, request, "folder_share_requested", &id)?;
            (id, 1)
        }
        Confirm {
            share_id, version, ..
        }
        | Revoke {
            share_id, version, ..
        } => {
            let share = db
                .query_row(
                    &format!("{SELECT} WHERE id=?"),
                    [share_id.to_string()],
                    Share::read,
                )
                .optional()?
                .ok_or_else(control::missing)?;
            let (relation, role, current) = membership(db, actor, &share.organization)?;
            if !share.manageable(actor, &tree, role == "admin") {
                return Err(control::missing());
            }
            control::check_version(current, Some(org_version))?;
            control::check_version(share.version, Some(*version))?;
            if share.state == "revoked" {
                return Err(control::conflict());
            }
            if let Confirm {
                folder_ids,
                recipient_ids,
                models,
                ..
            } = &input
            {
                if actor.tenant_id != share.source || relation != share.connection {
                    return Err(control::denied());
                }
                actor.administer_members()?;
                if share.state != "pending" {
                    return Err(control::conflict());
                }
                active_member(db, &share.source, &share.requester)?;
                Tree::for_member(db, &share.source, &share.requester)?.permit(&share.folder, 3)?;
                let folders = tree.shared_folder_ids(&share.folder)?;
                let (_, recipients) =
                    control::organizations::share_audience(db, actor, &share.organization)?;
                let recipients = recipients.ok_or_else(control::denied)?;
                if folders.len() != folder_ids.len()
                    || recipients.len() != recipient_ids.len()
                    || folders
                        .iter()
                        .copied()
                        .ne(folder_ids.iter().map(Uuid::to_string))
                    || recipients
                        .iter()
                        .zip(recipient_ids)
                        .any(|(row, id)| row["tenant_id"] != id.to_string())
                {
                    return Err(control::conflict());
                }
                if models.len()>32 {return Err(control::invalid());}
                for model in models {model.validate()?;}
                let mut insert=db.prepare("INSERT INTO folder_share_scope(share_id,source_tenant_id,folder_id) VALUES(?,?,?)")?;
                for folder in folders {
                    insert.execute(params![share.id, share.source, folder])?;
                }
                db.execute("UPDATE folder_shares SET state='active',confirmed_by=?,model_policy=?,version=version+1,updated_at=? WHERE id=?",
                            params![actor.member_id,serde_json::to_string(models)?,control::now(),share.id])?;
                control::bump_acl(db, &share.source)?;
                audit(db, actor, request, "folder_share_confirmed", &share.id)?;
            } else {
                revoke(db, actor, request, &share.id, &share.source)?;
                control::bump_acl(db, &share.source)?;
            }
            (share.id, share.version + 1)
        }
    };
    db.execute("INSERT INTO folder_share_operations(operation_id,tenant_id,member_id,signature,share_id,result_version)
                VALUES(?,?,?,?,?,?)",params![operation,actor.tenant_id,actor.member_id,signature,id,version])?;
    Ok(json!({"share_id":id,"version":version}))
}

fn audit(db: &Connection, actor: &Scope, request: &str, action: &str, id: &str) -> Result<()> {
    control::audit(
        db,
        Some(&actor.tenant_id),
        Some(&actor.member_id),
        request,
        action,
        id,
    )
}

fn revoke(db: &Connection, actor: &Scope, request: &str, id: &str, source: &str) -> Result<()> {
    db.execute("DELETE FROM folder_share_scope WHERE share_id=?", [id])?;
    if db.execute(
        "UPDATE folder_shares SET state='revoked',version=version+1,updated_at=?
        WHERE id=? AND source_tenant_id=? AND state!='revoked'",
        params![control::now(), id, source],
    )? != 1
    {
        return Err(control::conflict());
    }
    audit(db, actor, request, "folder_share_revoked", id)?;
    if actor.tenant_id != source {
        control::audit(db, Some(source), None, request, "folder_share_revoked", id)?;
    }
    Ok(())
}

// The caller already changes the source ACL in this same directory transaction.
fn scope_changed(
    db: &Connection,
    actor: &Scope,
    request: &str,
    ids: BTreeSet<String>,
) -> Result<()> {
    for id in ids {
        db.execute(
            "UPDATE folder_shares SET version=version+1,updated_at=? WHERE id=?",
            params![control::now(), id],
        )?;
        audit(db, actor, request, "folder_share_scope_changed", &id)?;
    }
    Ok(())
}

// Only newly created, inherited folders expand the approved set. Never backfill on re-inheritance.
pub(super) fn created(db: &Connection, actor: &Scope, request: &str, folder: &str) -> Result<()> {
    let mut stmt = db.prepare(
        "INSERT INTO folder_share_scope(share_id,source_tenant_id,folder_id)
        SELECT s.id,f.tenant_id,f.id FROM folders f
        JOIN folder_share_scope p ON p.folder_id=f.parent_id AND p.source_tenant_id=f.tenant_id
        JOIN folder_shares s ON s.id=p.share_id
        WHERE f.tenant_id=? AND f.id=? AND f.permission_mode='inherit' AND s.state='active'
        RETURNING share_id",
    )?;
    let ids = stmt
        .query_map(params![actor.tenant_id, folder], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    scope_changed(db, actor, request, ids)
}

// A separate, explicitly approved share rooted inside this branch is independent.
pub(super) fn detach(db: &Connection, actor: &Scope, request: &str, folder: &str) -> Result<()> {
    let mut stmt=db.prepare("WITH RECURSIVE branch(id) AS (
        SELECT ?1 UNION SELECT f.id FROM folders f JOIN branch b ON f.parent_id=b.id WHERE f.tenant_id=?2
        ) DELETE FROM folder_share_scope WHERE source_tenant_id=?2 AND folder_id IN (SELECT id FROM branch)
        AND share_id IN (SELECT id FROM folder_shares WHERE source_tenant_id=?2
            AND state='active' AND folder_id NOT IN (SELECT id FROM branch)) RETURNING share_id")?;
    let ids = stmt
        .query_map(params![folder, actor.tenant_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    scope_changed(db, actor, request, ids)
}

pub(super) fn deleted(db: &Connection, actor: &Scope, request: &str, folder: &str) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT s.id FROM folder_shares s JOIN folders f
        ON f.id=s.folder_id AND f.tenant_id=s.source_tenant_id
        WHERE s.source_tenant_id=? AND f.state='deleted' AND s.state!='revoked'",
    )?;
    let ids = stmt
        .query_map([&actor.tenant_id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        revoke(db, actor, request, &id, &actor.tenant_id)?;
    }
    detach(db, actor, request, folder)
}

pub(in crate::enterprise) fn membership_ended(
    db: &Connection,
    actor: &Scope,
    request: &str,
    relation: &str,
) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT id,source_tenant_id FROM folder_shares
        WHERE source_membership_id=? AND state!='revoked'",
    )?;
    let rows = stmt
        .query_map([relation], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if let Some((_, source)) = rows.first() {
        for (id, tenant) in &rows {
            revoke(db, actor, request, id, tenant)?;
        }
        control::bump_acl(db, source)?;
    }
    Ok(())
}
