//! Departments join companies. This module never grants access to employees or folders.
use super::*;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Role {
    #[default]
    Viewer,
    Editor,
    Admin,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Editor => "editor",
            Self::Admin => "admin",
        }
    }
    fn stored(role: &str) -> Result<Self> {
        match role {
            "viewer" => Ok(Self::Viewer),
            "editor" => Ok(Self::Editor),
            "admin" => Ok(Self::Admin),
            _ => Err(conflict()),
        }
    }
}

pub(crate) enum Query {
    List,
    Detail(String),
    Preview(String),
    Members(String),
    Pending(String),
}

pub(crate) enum Change {
    Approval(bool),
    Rotate,
    Join {
        code: String,
        requested: Option<Role>,
    },
    Review {
        request: String,
        approved: bool,
        role: Option<Role>,
    },
    Member {
        tenant: String,
        role: Option<Role>,
    },
    Leave,
}

#[derive(Serialize)]
struct Organization {
    id: String,
    name: String,
    owner_tenant_id: String,
    role: String,
    require_approval: bool,
    version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    invite_code_expires_at: Option<i64>,
}

const SELECT: &str = "SELECT o.id,o.name,o.owner_tenant_id,m.role,o.require_approval,o.version,o.invite_code_expires_at
 FROM organizations o JOIN organization_tenant_members m ON o.id=m.organization_id WHERE m.tenant_id=?1";

fn summary(row: &rusqlite::Row<'_>, actor: &Scope) -> rusqlite::Result<Organization> {
    let role: String = row.get(3)?;
    let expiry = if role == "admin" && actor.administer_members().is_ok() {
        row.get(6)?
    } else {
        None
    };
    Ok(Organization {
        id: row.get(0)?,
        name: row.get(1)?,
        owner_tenant_id: row.get(2)?,
        role,
        require_approval: row.get(4)?,
        version: row.get(5)?,
        invite_code_expires_at: expiry,
    })
}

fn visible(db: &Connection, actor: &Scope, oid: &str) -> Result<Organization> {
    db.query_row(
        &format!("{SELECT} AND o.id=?2"),
        params![actor.tenant_id, oid],
        |r| summary(r, actor),
    )
    .optional()?
    .ok_or_else(missing)
}

#[derive(Serialize)]
struct Preview {
    id: String,
    name: String,
    require_approval: bool,
    version: i64,
    invite_code_expires_at: i64,
}
fn preview(db: &Connection, code: &str) -> Result<Preview> {
    if code.len() != 16 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(missing());
    }
    db.query_row(
        "SELECT id,name,require_approval,version,invite_code_expires_at FROM organizations
        WHERE invite_code_digest=? AND invite_code_expires_at>?",
        params![digest(code), now()],
        |r| {
            Ok(Preview {
                id: r.get(0)?,
                name: r.get(1)?,
                require_approval: r.get(2)?,
                version: r.get(3)?,
                invite_code_expires_at: r.get(4)?,
            })
        },
    )
    .optional()?
    .ok_or_else(missing)
}

fn invite() -> (String, i64) {
    // Skip the fixed UUID version and variant bits.
    let raw = token();
    (format!("{}{}", &raw[..8], &raw[32..40]), now() + 7 * 86400)
}

#[derive(Serialize)]
struct Joined<'a> {
    id: String,
    organization_id: &'a str,
    tenant_id: &'a str,
    role: Role,
}

fn add_department<'a>(
    db: &Connection,
    oid: &'a str,
    tenant: &'a str,
    user: &str,
    role: Role,
) -> Result<Joined<'a>> {
    if db
        .prepare(
            "SELECT 1 FROM organization_tenant_members WHERE organization_id=? AND tenant_id=?",
        )?
        .exists([oid, tenant])?
        || !db
            .prepare("SELECT 1 FROM tenants WHERE id=? AND state='active'")?
            .exists([tenant])?
    {
        return Err(conflict());
    }
    let mid = id();
    db.execute("INSERT INTO organization_tenant_members(id,organization_id,tenant_id,role,representative_user_id,joined_at)
        VALUES(?,?,?,?,?,?)",params![mid,oid,tenant,role.name(),user,now()])?;
    Ok(Joined {
        id: mid,
        organization_id: oid,
        tenant_id: tenant,
        role,
    })
}

fn log(db: &Connection, actor: &Scope, req: &str, action: &str, resource: &str) -> Result<()> {
    audit(
        db,
        Some(&actor.tenant_id),
        Some(&actor.member_id),
        req,
        action,
        resource,
    )
}

impl Control {
    pub(crate) fn organization_query(&self, caller: &Scope, query: Query) -> Result<Value> {
        if caller.api_key_id.is_some() {
            return Err(denied());
        }
        self.read_scoped(caller, |db, actor| query_in_scope(db, actor, query))
    }

    pub(crate) fn organization_create(
        &self,
        caller: &Scope,
        oid: &str,
        name: &str,
        req: &str,
    ) -> Result<Value> {
        self.write_scoped(caller, |db, actor| {
            create_in_scope(db, actor, oid, name, req)
        })
    }

    pub(crate) fn organization_change(
        &self,
        caller: &Scope,
        oid: &str,
        version: i64,
        change: Change,
        req: &str,
    ) -> Result<Value> {
        self.write_scoped(caller, |db, actor| {
            change_in_scope(db, actor, oid, version, change, req)
        })
    }
}

fn query_in_scope(db: &Connection, actor: &Scope, query: Query) -> Result<Value> {
    match query {
        Query::List => {
            let mut stmt = db.prepare(&format!("{SELECT} ORDER BY o.name,o.id"))?;
            let rows = stmt
                .query_map([&actor.tenant_id], |r| summary(r, actor))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!(rows))
        }
        Query::Detail(oid) => Ok(json!(visible(db, actor, &oid)?)),
        Query::Preview(code) => {
            actor.administer_members()?;
            Ok(json!(preview(db, &code)?))
        }
        Query::Members(oid) => {
            let org = visible(db, actor, &oid)?;
            actor.administer_members()?;
            let mut stmt=db.prepare("SELECT m.id,t.id,t.name,m.role FROM organization_tenant_members m
                        JOIN tenants t ON t.id=m.tenant_id WHERE m.organization_id=? ORDER BY m.joined_at,m.id")?;
            let members = stmt
                .query_map([oid], |r| {
                    Ok(
                        json!({"id":r.get::<_,String>(0)?,"tenant_id":r.get::<_,String>(1)?,
                        "name":r.get::<_,String>(2)?,"role":r.get::<_,String>(3)?}),
                    )
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!({"version":org.version,"members":members}))
        }
        Query::Pending(oid) => {
            let org = visible(db, actor, &oid)?;
            actor.administer_members()?;
            if org.role != "admin" {
                return Err(denied());
            }
            let mut stmt=db.prepare("SELECT r.id,t.id,t.name,r.requested_role FROM organization_join_requests r
                        JOIN tenants t ON t.id=r.tenant_id WHERE r.organization_id=? AND r.status='pending' ORDER BY r.created_at,r.id")?;
            let pending = stmt
                .query_map([oid], |r| {
                    Ok(
                        json!({"id":r.get::<_,String>(0)?,"tenant_id":r.get::<_,String>(1)?,
                        "name":r.get::<_,String>(2)?,"requested_role":r.get::<_,String>(3)?}),
                    )
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!({"version":org.version,"requests":pending}))
        }
    }
}

fn create_in_scope(
    db: &Connection,
    actor: &Scope,
    oid: &str,
    name: &str,
    req: &str,
) -> Result<Value> {
    actor.administer_members()?;
    let name = name.trim();
    if !(1..=255).contains(&name.chars().count()) || name.contains('\0') {
        return Err(invalid());
    }
    if let Some((lead, existing)) = db
        .query_row(
            "SELECT owner_tenant_id,name FROM organizations WHERE id=?",
            [oid],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
    {
        if lead != actor.tenant_id || existing != name {
            return Err(conflict());
        }
        return Ok(json!({"organization":visible(db,actor,oid)?}));
    }
    let (code, expiry) = invite();
    db.execute("INSERT INTO organizations(id,name,owner_tenant_id,owner_id,invite_code_digest,invite_code_expires_at,created_at,updated_at)
                VALUES(?,?,?,?,?,?,?,?)",params![oid,name,actor.tenant_id,actor.session.user_id,digest(&code),expiry,now(),now()])?;
    add_department(
        db,
        oid,
        &actor.tenant_id,
        &actor.session.user_id,
        Role::Admin,
    )?;
    log(db, actor, req, "organization_created", oid)?;
    Ok(json!({"organization":visible(db,actor,oid)?,"invite_code":code}))
}

fn change_in_scope(
    db: &Connection,
    actor: &Scope,
    oid: &str,
    version: i64,
    change: Change,
    req: &str,
) -> Result<Value> {
    actor.administer_members()?;
    if version < 1 {
        return Err(invalid());
    }
    let tenant = &actor.tenant_id;
    // Admission uses a current invitation. All other actions require membership.
    let lead = if let Change::Join {
        ref code,
        requested,
    } = change
    {
        let info = preview(db, code)?;
        if info.id != oid {
            return Err(missing());
        }
        if info.version != version || info.require_approval != requested.is_some() {
            return Err(conflict());
        }
        if db.prepare("SELECT 1 FROM organization_join_requests WHERE organization_id=?1 AND tenant_id=?2 AND status='pending'
                    UNION ALL SELECT 1 FROM organization_tenant_members WHERE organization_id=?1 AND tenant_id=?2")?.exists(params![oid,tenant])?{return Err(conflict())}
        None
    } else {
        let org = visible(db, actor, oid)?;
        if !matches!(change, Change::Leave) && org.role != "admin" {
            return Err(denied());
        }
        if org.version != version {
            return Err(conflict());
        }
        Some(org.owner_tenant_id)
    };
    let mut result = json!({"version":version.checked_add(1).ok_or_else(conflict)?});
    let (action, target) = match change {
        Change::Approval(required) => {
            if db.execute(
                "UPDATE organizations SET require_approval=?1 WHERE id=?2 AND require_approval<>?1",
                params![required, oid],
            )? != 1
            {
                return Err(conflict());
            }
            ("organization_updated", oid.to_owned())
        }
        Change::Rotate => {
            let (code, expiry) = invite();
            db.execute(
                "UPDATE organizations SET invite_code_digest=?,invite_code_expires_at=? WHERE id=?",
                params![digest(&code), expiry, oid],
            )?;
            result["invite_code"] = json!(code);
            ("organization_invite_code_rotated", oid.to_owned())
        }
        Change::Join {
            requested: None, ..
        } => {
            let member = add_department(db, oid, tenant, &actor.session.user_id, Role::Viewer)?;
            result["member"] = json!(member);
            ("organization_joined", member.id)
        }
        Change::Join {
            requested: Some(role),
            ..
        } => {
            let rid = id();
            db.execute("INSERT INTO organization_join_requests(id,organization_id,tenant_id,user_id,requested_role,status,created_at)
                        VALUES(?,?,?,?,?,'pending',?)",params![rid,oid,tenant,actor.session.user_id,role.name(),now()])?;
            result["request"] = json!({"id":rid,"status":"pending","requested_role":role});
            ("organization_join_requested", rid)
        }
        Change::Review {
            request,
            approved,
            role,
        } => {
            let (tid,applicant,requested,status):(String,String,String,String)=db.query_row(
                        "SELECT tenant_id,user_id,requested_role,status FROM organization_join_requests WHERE organization_id=? AND id=?",
                        params![oid,request],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?.ok_or_else(missing)?;
            if status != "pending" {
                return Err(conflict());
            }
            if approved {
                let final_role = role.unwrap_or(Role::stored(&requested).unwrap_or_default());
                result["member"] = json!(add_department(db, oid, &tid, &applicant, final_role)?);
            } else if role.is_some() {
                return Err(invalid());
            }
            let status = if approved { "approved" } else { "rejected" };
            db.execute("UPDATE organization_join_requests SET status=?,reviewed_by=?,reviewed_at=? WHERE id=?",
                        params![status,actor.session.user_id,now(),request])?;
            result["request"] = json!({"id":request,"status":status});
            (
                if approved {
                    "organization_join_approved"
                } else {
                    "organization_join_rejected"
                },
                request,
            )
        }
        Change::Member { ref tenant, role } => {
            if lead.as_ref() == Some(tenant) {
                return Err(conflict());
            }
            if tenant == &actor.tenant_id {
                return Err(denied());
            }
            let (mid,old,state):(String,String,String)=db.query_row(
                        "SELECT m.id,m.role,t.state FROM organization_tenant_members m JOIN tenants t ON t.id=m.tenant_id
                         WHERE m.organization_id=? AND m.tenant_id=?",params![oid,tenant],
                         |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or_else(missing)?;
            if let Some(role) = role {
                if role.name() == old || (state != "active" && role > Role::stored(&old)?) {
                    return Err(conflict());
                }
                db.execute(
                    "UPDATE organization_tenant_members SET role=? WHERE id=?",
                    params![role.name(), mid],
                )?;
                result["member"] = json!({"id":mid,"tenant_id":tenant,"role":role});
                ("organization_member_role_changed", mid)
            } else {
                db.execute("DELETE FROM organization_tenant_members WHERE id=?", [&mid])?;
                result["success"] = json!(true);
                ("organization_member_removed", mid)
            }
        }
        Change::Leave => {
            if lead.as_ref() == Some(tenant) {
                return Err(conflict());
            }
            let mid:String=db.query_row("DELETE FROM organization_tenant_members WHERE organization_id=? AND tenant_id=? RETURNING id",
                        params![oid,tenant],|r|r.get(0))?;
            result = json!({"success":true});
            ("organization_left", mid)
        }
    };
    if matches!(action, "organization_member_removed" | "organization_left")
        || (action == "organization_member_role_changed"
            && !db.prepare("SELECT 1 FROM organization_tenant_members WHERE id=? AND role IN ('editor','admin')")?
                .exists([&target])?)
    {
        crate::enterprise::library::shares::membership_ended(db, actor, req, &target)?;
    }
    if db.execute(
        "UPDATE organizations SET version=version+1,updated_at=? WHERE id=? AND version=?",
        params![now(), oid, version],
    )? != 1
    {
        return Err(conflict());
    }
    log(db, actor, req, action, &target)?;
    if matches!(
        action,
        "organization_updated" | "organization_invite_code_rotated"
    ) {
        result["organization"] = json!(visible(db, actor, oid)?);
    }
    Ok(result)
}

/// The audience is company membership data. Keep the same visibility as Query::Members.
pub(in crate::enterprise) fn share_audience(
    db: &Connection,
    actor: &Scope,
    oid: &str,
) -> Result<(i64, Option<Vec<Value>>)> {
    let org = visible(db, actor, oid)?;
    if Role::stored(&org.role)? < Role::Editor {
        return Err(denied());
    }
    if actor.administer_members().is_err() {
        return Ok((org.version, None));
    }
    let mut stmt = db.prepare(
        "SELECT t.id,t.name FROM organization_tenant_members m
         JOIN tenants t ON t.id=m.tenant_id
         WHERE m.organization_id=? AND t.id<>? AND t.state='active'
         ORDER BY t.name,t.id",
    )?;
    let recipients = stmt
        .query_map(params![oid, actor.tenant_id], |row| {
            Ok(json!({"tenant_id":row.get::<_,String>(0)?, "name":row.get::<_,String>(1)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok((org.version, Some(recipients)))
}
