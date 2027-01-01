//! Application credentials, employee approval and single-directory read grants.
use super::super::library::{self, shared::Destination};
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};

mod mappings;
pub(crate) use mappings::resolve_mapping;

pub(crate) fn valid_url(s: &str) -> Result<reqwest::Url> {
    let u = reqwest::Url::parse(s).map_err(|_| invalid())?;
    if s.len() > 2048
        || u.as_str() != s
        || u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || !(u.scheme() == "https"
            || u.scheme() == "http"
                && matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
    {
        return Err(invalid());
    }
    Ok(u)
}
pub(crate) fn challenge(v: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes()))
}
fn limited() -> anyhow::Error {
    Rejected(429, "quota_exceeded", "应用访问额度已用完").into()
}
fn audit_app(
    db: &Connection,
    tenant: Option<&str>,
    app: &str,
    req: &str,
    action: &str,
    resource: &str,
) -> Result<()> {
    events::Event {
        tenant,
        actor: ("application", app),
        request: req,
        action,
        resource,
        stage: "completed",
        result: "ok",
    }
    .insert(db)
}
fn rows(db: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Vec<Value>> {
    let mut st = db.prepare(sql)?;
    let mut list = vec![];
    for row in st.query_map(p, |r| r.get::<_, String>(0))? {
        list.push(serde_json::from_str(&row?)?)
    }
    Ok(list)
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Platform {
    Create {
        name: String,
        purpose: String,
        callback: String,
    },
    Policy {
        app: String,
        version: i64,
        rate_limit_per_minute: u32,
        token_minutes: u32,
    },
    Rotate {
        app: String,
        version: i64,
    },
    Stop {
        app: String,
        version: i64,
    },
}
// A missing row gives both existing and new apps the same defaults.
const DEFAULT_TOKEN_MINUTES: u32 = 10;
fn token_minutes(db: &Connection, app: &str) -> Result<u32> {
    Ok(db
        .query_row(
            "SELECT token_minutes FROM access_policies WHERE app=?",
            [app],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(DEFAULT_TOKEN_MINUTES))
}

pub(crate) fn platform_access(
    c: &Control,
    s: &Session,
    cmd: Option<Platform>,
    req: &str,
    https: bool,
) -> Result<Value> {
    c.write(|db| {
        let a = platform::admin(db, s)?;
        let secret = format!("app_{}", token());
        let (app, action) = match cmd {
            None => return Ok(json!(rows(db, "SELECT json_object('id',id,'name',name,'purpose',purpose,'callback',callback,'active',digest IS NOT
                NULL,'version',version,'rate_limit_per_minute',coalesce(rate_limit_per_minute,0),
                'token_minutes',coalesce(token_minutes,?)) FROM access_apps LEFT JOIN access_policies ON app=id ORDER BY name", [DEFAULT_TOKEN_MINUTES])?)),
            Some(Platform::Policy { app, version, rate_limit_per_minute, token_minutes: minutes }) => {
                if !(1..=DEFAULT_SESSION_SECONDS / 60).contains(&minutes) {
                    return Err(invalid());
                }
                if db.execute("UPDATE access_apps SET version=version+1 WHERE id=? AND version=?",
                    params![app,version])? != 1 {
                    return Err(conflict());
                }
                if token_minutes(db, &app)? != minutes {
                    // Pending consent and codes were created under another lifetime.
                    // Never extend or otherwise change an already issued token.
                    db.execute("DELETE FROM access_flows WHERE token IS NULL AND enabled IN
                        (SELECT id FROM access_enables WHERE app=?)", [&app])?;
                }
                db.execute("INSERT INTO access_policies(app,rate_limit_per_minute,token_minutes) VALUES(?,?,?)
                    ON CONFLICT(app) DO UPDATE SET rate_limit_per_minute=excluded.rate_limit_per_minute,
                    token_minutes=excluded.token_minutes", params![app, rate_limit_per_minute, minutes])?;
                (app, "application_policy_updated")
            }
            Some(Platform::Create {
                name: n,
                purpose,
                callback,
            }) => {
                if valid_url(&callback)?.scheme() != "https" && https {
                    return Err(invalid());
                }
                let app = id();
                if db.execute(
                    "INSERT OR IGNORE INTO access_apps(id,name,purpose,callback,digest) VALUES(?,?,?,?,?)",
                    params![app, name(&n)?, name(&purpose)?, callback, digest(&secret)],
                )? != 1
                {
                    return Err(conflict());
                }
                (app, "application_registered")
            }
            Some(op) => {
                let (app, version, stop) = match op {
                    Platform::Rotate { app, version } => (app, version, false),
                    Platform::Stop { app, version } => (app, version, true),
                    _ => unreachable!(),
                };
                if db.execute(
                    "UPDATE access_apps SET digest=?,version=version+1 WHERE id=? AND version=?",
                    params![(!stop).then(|| digest(&secret)), app, version],
                )? != 1
                {
                    return Err(conflict());
                }
                db.execute("DELETE FROM access_enables WHERE app=?", [&app])?;
                (
                    app,
                    if stop {
                        "application_stopped"
                    } else {
                        "application_rotated"
                    },
                )
            }
        };
        events::Event {
            tenant: None,
            actor: ("user", &a.user_id),
            request: req,
            action,
            resource: &app,
            stage: "completed",
            result: "ok",
        }
        .insert(db)?;
        Ok(json!({"id":app,"secret":matches!(action,"application_registered"|"application_rotated").then_some(secret)}))
    })
}

// Compute the menu and validate the actual POST through the same query.
// A policy names a single recipient membership and a single source share.
fn choices(db: &Connection, a: &Scope) -> Result<Vec<Value>> {
    let tree = library::Tree::load(db, a)?;
    let mut out = vec![];
    for mut row in rows(
        db,
        "SELECT json_object('enabled',e.id,'app',p.name,'purpose',p.purpose,'recipient',t.name,
            'receiver',coalesce(b.id,''),'folder',f.id,'name',f.name,'share',coalesce(s.id,''),'version',coalesce(s.version,0),
            'organization',coalesce(o.name,''),'models',coalesce(s.model_policy,'[]'),'acl',?2)
            FROM folders f JOIN access_enables e JOIN access_apps p ON p.id=e.app AND p.digest IS NOT NULL
            JOIN tenants t ON t.id=e.tenant AND t.state='active'
            LEFT JOIN folder_shares s ON s.source_tenant_id=f.tenant_id AND s.folder_id=f.id AND s.state='active' AND
            t.id!=f.tenant_id
            LEFT JOIN organizations o ON o.id=s.organization_id
            LEFT JOIN organization_tenant_members b ON b.tenant_id=t.id AND b.organization_id=o.id
            WHERE f.tenant_id=?1 AND f.state='active' AND (t.id=f.tenant_id OR (b.id IS NOT NULL AND ?3 AND EXISTS(
            SELECT 1 FROM organization_tenant_members x WHERE x.id=s.source_membership_id AND x.tenant_id=f.tenant_id
            AND x.organization_id=s.organization_id AND x.role IN ('editor','admin'))))",
        params![a.tenant_id, a.acl_version, a.administer_members().is_ok()],
    )? {
        if tree.level(row["folder"].as_str().unwrap())? < 3 {
            continue;
        }
        row["choice"] = json!(digest(&row.to_string()));
        out.push(row)
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Manage {
    Enable {
        app: String,
        version: i64,
    },
    Disable {
        enabled: String,
    },
    Map {
        enabled: String,
        external_id: String,
        member_id: String,
    },
    Unmap {
        mapping_id: String,
    },
    Diagnose {
        mapping_id: String,
        audience: String,
    },
    Permit {
        choice: String,
        evidence: bool,
        save: bool,
        target: Option<Destination>,
    },
    Remove {
        permit: String,
    },
    Approve {
        request_id: String,
        scope_id: String,
        snapshot: String,
    },
    Deny {
        request_id: String,
    },
    Revoke {
        grant_id: String,
    },
    Preview {
        request_id: String,
    },
}
pub(crate) fn manage(c: &Control, caller: &Scope, cmd: Option<Manage>, req: &str) -> Result<Value> {
    match cmd {
        None => c.read_scoped(caller, |db, a| panel(db, a)),
        Some(cmd) => c.write_scoped(caller, |db, a| change(db, a, cmd, req)),
    }
}

fn panel(db: &Connection, a: &Scope) -> Result<Value> {
    let t = &a.tenant_id;
    let m = &a.member_id;
    let apps = if a.administer_members().is_ok() {
        rows(db, "SELECT json_object('app',p.id,'name',p.name,'purpose',p.purpose,'version',p.version,'enabled',e.id,
            'mapping_required',json(CASE WHEN mode.enabled IS NULL THEN 'false' ELSE 'true' END)) FROM
            access_apps p LEFT JOIN access_enables e ON e.app=p.id AND e.tenant=?
            LEFT JOIN access_mapping_mode mode ON mode.enabled=e.id WHERE p.digest IS NOT NULL ORDER BY
            p.name", [t])?
    } else {
        vec![]
    };
    let mut grants=rows(db,"SELECT
     json_object('id',g.id,'name',p.name,'expires',g.expires,'audience',g.audience,'scope_id',g.permit,'source',t.name,'folder',r.folder,'title',f.name,'organization',coalesce(o.name,''),'evidence',r.evidence,'save',r.save,'target',r.target)
     FROM access_flows g JOIN access_permits r ON r.id=g.permit JOIN tenants t ON t.id=r.source JOIN folders f ON
     f.id=r.folder LEFT JOIN folder_shares s ON s.id=r.share LEFT JOIN organizations o ON o.id=s.organization_id
     JOIN access_enables e ON e.id=g.enabled JOIN access_apps p ON p.id=e.app WHERE g.member=? AND g.session IS
     NOT NULL AND g.expires>?",params![m,now()])?;
    grants.retain(|g| {
        let Some((enable, stamp, session, version)) = db
            .query_row(
                "SELECT enabled,snapshot,session,scope_version FROM access_flows WHERE id=?",
                [g["id"].as_str()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .ok()
        else {
            return false;
        };
        scope(db, &session, t, version).is_ok()
            && available(
                db,
                &enable,
                m,
                g["audience"].as_str().unwrap(),
                g["scope_id"].as_str(),
            )
            .is_ok_and(|(fresh, _)| fresh == stamp)
    });
    let tree = library::Tree::load(db, a)?;
    let mut permits=rows(db,"SELECT
     json_object('id',r.id,'app',p.name,'recipient',t.name,'folder',r.folder,'name',f.name,'save',r.save,'target',r.target,'evidence',r.evidence)
     FROM access_permits r JOIN access_enables e ON e.id=r.enabled JOIN access_apps p ON p.id=e.app JOIN tenants
     t ON t.id=e.tenant JOIN folders f ON f.id=r.folder WHERE r.source=?",[t])?;
    permits.retain_mut(|r| {
        if tree
            .level(r["folder"].as_str().unwrap())
            .is_ok_and(|v| v >= 3)
        {
            return true;
        }
        if a.administer_members().is_err() {
            return false;
        }
        *r = json!({"id":r["id"],"app":r["app"],"recipient":r["recipient"],"restricted":true});
        true
    });
    Ok(
        json!({"apps":apps,"choices":choices(db,a)?,"grants":grants,"permits":permits,
        "member_id":m,"tenant_id":t,"mappings":mappings::list(db,a)?}),
    )
}

fn change(db: &Connection, a: &Scope, cmd: Manage, req: &str) -> Result<Value> {
    let t = &a.tenant_id;
    let m = &a.member_id;
    let (action, resource) = match cmd {
        Manage::Enable { app, version } => {
            a.administer_members()?;
            let enabled = id();
            if db.execute("INSERT OR IGNORE INTO access_enables SELECT ?,id,? FROM access_apps WHERE id=? AND version=? AND digest IS
                NOT NULL", params![enabled, t, app, version])? != 1 {
                return Err(conflict());
            }
            ("application_enabled", enabled)
        }
        Manage::Disable { enabled } => {
            a.administer_members()?;
            if db.execute(
                "DELETE FROM access_enables WHERE id=? AND tenant=?",
                params![enabled, t],
            )? != 1
            {
                return Err(missing());
            }
            ("application_disabled", enabled)
        }
        Manage::Map {
            enabled,
            external_id,
            member_id,
        } => (
            "application_member_mapped",
            mappings::create(db, a, &enabled, &external_id, &member_id)?,
        ),
        Manage::Unmap { mapping_id } => {
            mappings::remove(db, a, &mapping_id)?;
            ("application_member_unmapped", mapping_id)
        }
        Manage::Diagnose {
            mapping_id,
            audience,
        } => {
            let result = mappings::diagnose(db, a, &mapping_id, &audience)?;
            audit(
                db,
                Some(t),
                Some(m),
                req,
                "application_mapping_checked",
                &mapping_id,
            )?;
            return Ok(result);
        }
        Manage::Permit {
            choice,
            evidence,
            save,
            target,
        } => {
            let v = choices(db, a)?
                .into_iter()
                .find(|v| v["choice"] == choice)
                .ok_or_else(stale)?;
            if !evidence && (save || target.is_some()) {
                return Err(invalid());
            }
            let dest = if let Some(dest) = target {
                dest.validate()?;
                if v["share"] != ""
                    && !serde_json::from_str::<Vec<Destination>>(v["models"].as_str().unwrap())?
                        .contains(&dest)
                {
                    return Err(denied());
                }
                serde_json::to_string(&dest)?
            } else {
                String::new()
            };
            let key = id();
            if db.execute(
                "INSERT OR IGNORE INTO access_permits VALUES(?,?,?,?,?,?,?,?,?,?)",
                params![
                    key,
                    v["enabled"].as_str(),
                    t,
                    v["folder"].as_str(),
                    v["share"].as_str(),
                    v["receiver"].as_str(),
                    v["version"].as_i64(),
                    evidence,
                    save,
                    dest
                ],
            )? != 1
            {
                return Err(conflict());
            }
            ("application_permitted", key)
        }
        Manage::Remove { permit } => {
            let folder: String = db
                .query_row(
                    "SELECT folder FROM access_permits WHERE id=? AND source=?",
                    params![permit, t],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(missing)?;
            if a.administer_members().is_err() {
                library::Tree::load(db, a)?.permit(&folder, 3)?
            }
            db.execute("DELETE FROM access_permits WHERE id=?", [&permit])?;
            ("application_permission_removed", permit)
        }
        Manage::Deny { request_id } => {
            if db.execute(
                "DELETE FROM access_flows WHERE id=? AND member=? AND session IS NULL",
                params![request_id, m],
            )? != 1
            {
                return Err(missing());
            }
            ("delegation_denied", request_id)
        }
        Manage::Revoke { grant_id } => {
            if db.execute(
                "DELETE FROM access_flows WHERE id=? AND member=?",
                params![grant_id, m],
            )? != 1
            {
                return Err(missing());
            }
            ("delegation_revoked", grant_id)
        }

        op => return consent(db, a, op, req),
    };
    audit(db, Some(t), Some(m), req, action, &resource)?;
    Ok(json!({"id":resource}))
}

fn consent(db: &Connection, a: &Scope, op: Manage, req: &str) -> Result<Value> {
    let t = &a.tenant_id;
    let m = &a.member_id;
    let (rid, selection) = match op {
        Manage::Preview { request_id } => (request_id, None),
        Manage::Approve {
            request_id,
            scope_id,
            snapshot,
        } => (request_id, Some((scope_id, snapshot))),
        _ => unreachable!(),
    };
    let (enabled, audience, state, prior, n, purpose, cb, app): (
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
    ) = db
        .query_row("SELECT g.enabled,g.audience,g.callback_state,g.snapshot,p.name,p.purpose,p.callback,p.id FROM access_flows g JOIN
            access_enables e ON e.id=g.enabled JOIN access_apps p ON p.id=e.app WHERE g.id=? AND g.member=? AND
            g.session IS NULL AND g.expires>?", params![rid, m, now()], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })
        .optional()?
        .ok_or_else(missing)?;
    let (stamp, items) = available(db, &enabled, m, &audience, None)?;
    if prior != stamp {
        return Err(stale());
    }
    let snapshot = digest(&format!(
        "{}:{}:{}:{}",
        rid, a.session.digest, a.session.scope_version, stamp
    ));
    let Some((key, expected)) = selection else {
        return Ok(json!({
            "name":n,"purpose":purpose,"callback":cb,"audience":audience,
            "snapshot":snapshot,"request_id":rid,"token_minutes":token_minutes(db, &app)?,
            "scopes":items.iter().map(Permit::public).collect::<Vec<_>>()
        }));
    };
    if expected != snapshot || !items.iter().any(|p| p.id == key) {
        return Err(stale());
    }
    let code = token();
    let (chosen, _) = available(db, &enabled, m, &audience, Some(&key))?;
    db.execute(
        "UPDATE access_flows SET snapshot=?,permit=?,session=?,scope_version=?,code=?,expires=? WHERE id=?",
        params![
            chosen,
            key,
            a.session.digest,
            a.session.scope_version,
            digest(&code),
            now() + 60,
            rid
        ],
    )?;
    audit(db, Some(t), Some(m), req, "delegation_approved", &rid)?;
    let mut url = valid_url(&cb)?;
    url.query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("state", &state);
    Ok(json!({"redirect":url.as_str()}))
}

#[derive(Serialize, Clone)]
pub(crate) struct Permit {
    pub id: String,
    pub source: String,
    pub folder: String,
    pub share: String,
    name: String,
    department: String,
    organization: String,
    stamp: String,
    pub evidence: bool,
    pub save: bool,
    pub target: String,
}
impl Permit {
    pub fn public(&self) -> Value {
        json!({"scope_id":self.id,"source":self.department,"organization":self.organization,"name":self.name,"shared":!self.share.is_empty(),"evidence":self.evidence,"save":self.save,"target":self.target})
    }
}
fn available(
    db: &Connection,
    enabled: &str,
    m: &str,
    aud: &str,
    selected: Option<&str>,
) -> Result<(String, Vec<Permit>)> {
    let (t, acl, version): (String, i64, i64) = db
        .query_row("SELECT t.id,t.acl_version,u.session_version FROM access_enables e JOIN tenants t ON t.id=e.tenant JOIN
            tenant_members m ON m.tenant_id=t.id JOIN users u ON u.id=m.user_id WHERE e.id=? AND m.id=? AND
            m.state='active' AND t.state='active' AND u.enabled=1", params![enabled, m], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?
        .ok_or_else(denied)?;
    let tree = library::Tree::for_member(db, &t, m)?;
    let mut q = db.prepare("SELECT p.id,p.source,p.folder,p.share,f.name,t.name,p.evidence,p.save,p.target,
        json_array(t.acl_version,o.version,b.id,s.source_membership_id,s.version),coalesce(o.name,'')
        FROM access_permits p JOIN folders f ON f.id=p.folder AND f.tenant_id=p.source AND f.state='active'
        JOIN tenants t ON t.id=p.source AND t.state='active'
        LEFT JOIN folder_shares s ON s.id=p.share AND s.source_tenant_id=p.source AND s.folder_id=p.folder AND
        s.version=p.share_version AND s.state='active'
        LEFT JOIN organizations o ON o.id=s.organization_id
        LEFT JOIN organization_tenant_members b ON b.id=p.receiver AND b.organization_id=o.id AND b.tenant_id=?1
        WHERE p.enabled=?2 AND (?3 IS NULL OR p.id=?3) AND ( (p.source=?1 AND p.share='') OR
        (p.source!=?1 AND b.id IS NOT NULL AND b.role IN ('admin','editor','viewer') AND s.permission='viewer'
        AND (p.target='' OR EXISTS(SELECT 1 FROM json_each(s.model_policy) j WHERE
        json_extract(j.value,'$.model')=json_extract(p.target,'$.model') AND
        json_extract(j.value,'$.proxy')=json_extract(p.target,'$.proxy') AND
        json_extract(j.value,'$.url')=json_extract(p.target,'$.url')))
        AND EXISTS(SELECT 1 FROM organization_tenant_members a WHERE a.id=s.source_membership_id AND
        a.organization_id=o.id AND a.tenant_id=t.id AND a.role IN ('admin','editor'))
        AND EXISTS(SELECT 1 FROM folder_share_scope r WHERE r.share_id=s.id AND r.source_tenant_id=t.id AND
        r.folder_id=f.id)))
        ORDER BY p.id")?;
    let mut items = vec![];
    for p in q.query_map(params![t, enabled, selected], |r| {
        Ok(Permit {
            id: r.get(0)?,
            source: r.get(1)?,
            folder: r.get(2)?,
            share: r.get(3)?,
            name: r.get(4)?,
            department: r.get(5)?,
            evidence: r.get(6)?,
            save: r.get(7)?,
            target: r.get(8)?,
            stamp: r.get(9)?,
            organization: r.get(10)?,
        })
    })? {
        let p = p?;
        if !p.target.is_empty() {
            let dest: Destination = serde_json::from_str(&p.target)?;
            dest.validate()?;
        }
        if aud == "mcp" && p.target.is_empty() {
            continue;
        }
        if p.source == t && tree.level(&p.folder)? < 1 {
            continue;
        }
        items.push(p);
    }
    // Preserve the pre-mapping snapshot for departments that have never opted in.
    // Once enabled, every stage is bound to this exact mapping, including rechecks.
    let fields = (m, enabled, aud, acl, version, &items);
    let stamp = match mappings::current(db, enabled, m)? {
        Some(mapping) => digest(&serde_json::to_string(&(fields, mapping))?),
        None => digest(&serde_json::to_string(&fields)?),
    };
    Ok((stamp, items))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Start {
    tenant_id: String,
    member_id: String,
    mapping_id: Option<String>,
    state: String,
    challenge: String,
    audience: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Exchange {
    code: String,
    verifier: String,
    audience: String,
}
fn app_id(db: &Connection, key: &str) -> Result<String> {
    db.query_row(
        "SELECT id FROM access_apps WHERE digest=?",
        [digest(key)],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(unauthenticated)
}
pub(crate) fn start(c: &Control, key: &str, s: Start, req: &str) -> Result<Value> {
    if !(16..=256).contains(&s.state.len())
        || !s
            .state
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        || URL_SAFE_NO_PAD
            .decode(&s.challenge)
            .map_or(true, |v| v.len() != 32)
        || !matches!(s.audience.as_str(), "mcp" | "rest")
    {
        return Err(invalid());
    }
    c.write(|db| {
        let app = app_id(db, key)?;
        db.execute("DELETE FROM access_flows WHERE expires<=?", [now()])?;
        let e: String = db
            .query_row(
                "SELECT id FROM access_enables WHERE tenant=? AND app=?",
                params![s.tenant_id, app],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(denied)?;
        if mappings::current(db, &e, &s.member_id)? != s.mapping_id {
            return Err(denied());
        }
        let (stamp, items) = available(db, &e, &s.member_id, &s.audience, None)?;
        if items.is_empty() {
            return Err(denied());
        }
        quota(db, &app, 0)?;
        let rid = id();
        db.execute(
            "INSERT INTO access_flows(id,enabled,member,audience,callback_state,challenge,snapshot,expires)
                VALUES(?,?,?,?,?,?,?,?)",
            params![
                rid,
                e,
                s.member_id,
                s.audience,
                s.state,
                s.challenge,
                stamp,
                now() + 300
            ],
        )?;
        audit_app(
            db,
            Some(&s.tenant_id),
            &app,
            req,
            "delegation_requested",
            &rid,
        )?;
        Ok(json!({"request_id":rid}))
    })
}

pub(crate) struct Delegated {
    pub id: String,
    pub user: String,
    pub member: String,
    pub tenant: String,
    pub app: String,
    pub audience: String,
    pub expires: i64,
    pub permit: Permit,
}
impl Delegated {
    pub fn identity(&self) -> Value {
        json!({"grant_id":self.id,"app_id":self.app,"user_id":self.user,"member_id":self.member,"tenant_id":self.tenant,"audience":self.audience,"expires":self.expires})
    }
    pub fn audit(&self, db: &Connection, req: &str, action: &str) -> Result<()> {
        audit(
            db,
            Some(&self.tenant),
            Some(&self.member),
            req,
            action,
            &self.id,
        )?;
        audit_app(
            db,
            Some(&self.tenant),
            &self.app,
            req,
            action,
            &self.permit.id,
        )?;
        if self.tenant != self.permit.source {
            audit_app(
                db,
                Some(&self.permit.source),
                &self.app,
                req,
                action,
                &self.permit.share,
            )?
        }
        Ok(())
    }
}
pub(crate) fn resolve(db: &Connection, key: &str, aud: &str) -> Result<Delegated> {
    let (id, app, enabled, t, m, session, version, stamp, permit, expires): (
        String,
        String,
        String,
        String,
        String,
        String,
        i64,
        String,
        String,
        i64,
    ) = db
        .query_row("SELECT g.id,p.id,e.id,e.tenant,g.member,g.session,g.scope_version,g.snapshot,g.permit,g.expires FROM
            access_flows g JOIN access_enables e ON e.id=g.enabled JOIN access_apps p ON p.id=e.app AND p.digest IS NOT
            NULL WHERE g.token=? AND g.audience=? AND g.expires>?", params![digest(key), aud, now()], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        })
        .optional()?
        .ok_or_else(unauthenticated)?;
    let actor = scope(db, &session, &t, version)?;
    let (latest, items) = available(db, &enabled, &m, aud, Some(&permit))?;
    if actor.member_id != m || stamp != latest {
        return Err(stale());
    }
    let p = items
        .into_iter()
        .find(|p| p.id == permit)
        .ok_or_else(denied)?;
    file_operations_ready(db, &p.source, "", None)?;
    Ok(Delegated {
        id,
        app,
        user: actor.session.user_id,
        member: m,
        tenant: t,
        audience: aud.into(),
        expires,
        permit: p,
    })
}
pub(crate) fn exchange(c: &Control, key: &str, e: Exchange, req: &str) -> Result<Value> {
    if !(43..=128).contains(&e.verifier.len())
        || !e
            .verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    {
        return Err(invalid());
    }
    c.write(|db| {
        let app = app_id(db, key)?;
        let ttl = token_minutes(db, &app)? * 60;
        let secret = format!("dlg_{}", token());
        if db.execute(
            "UPDATE access_flows SET token=?,code=NULL,expires=? WHERE code=? AND challenge=? AND audience=? AND
                expires>? AND enabled IN (SELECT id FROM access_enables WHERE app=?)",
            params![
                digest(&secret),
                now() + i64::from(ttl),
                digest(&e.code),
                challenge(&e.verifier),
                e.audience,
                now(),
                app
            ],
        )? != 1
        {
            return Err(unauthenticated());
        }
        let d = resolve(db, &secret, &e.audience)?;
        d.audit(db, req, "delegation_issued")?;
        let mut value = d.identity();
        value["access_token"] = json!(secret);
        value["expires_in"] = json!(ttl);
        Ok(value)
    })
}
pub(crate) fn revoke(c: &Control, key: &str, req: &str) -> Result<Value> {
    c.write(|db| {
        let (id, t, m): (String, String, String) = db
            .query_row("SELECT g.id,e.tenant,g.member FROM access_flows g JOIN access_enables e ON e.id=g.enabled WHERE g.token=?", [digest(key)], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?
            .ok_or_else(unauthenticated)?;
        db.execute("DELETE FROM access_flows WHERE id=?", [&id])?;
        audit(db, Some(&t), Some(&m), req, "delegation_revoked", &id)?;
        Ok(json!({"revoked":true}))
    })
}
fn quota(db: &Connection, app: &str, n: usize) -> Result<()> {
    let minute = now() / 60;
    if db.execute("UPDATE access_apps SET calls=iif(minute=?1,calls,0)+1,chars=iif(minute=?1,chars,0)+?2,minute=?1 WHERE id=?3
        AND (minute!=?1 OR NOT EXISTS (SELECT 1 FROM access_policies
            WHERE app=?3 AND rate_limit_per_minute>0 AND calls>=rate_limit_per_minute))", params![minute, n, app])? != 1 {
        return Err(limited());
    }
    Ok(())
}
pub(crate) fn deliver(
    db: &Connection,
    key: &str,
    actor: &Delegated,
    req: &str,
    action: &str,
    n: usize,
) -> Result<()> {
    let live = resolve(db, key, &actor.audience)?;
    if live.id != actor.id {
        return Err(stale());
    }
    quota(db, &live.app, n)?;
    if db.execute(
        "UPDATE access_flows SET calls=calls+1,chars=chars+? WHERE id=?",
        params![n, live.id],
    )? != 1
    {
        return Err(stale());
    }
    live.audit(db, req, action)
}
