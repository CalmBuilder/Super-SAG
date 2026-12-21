use super::mode;
use anyhow::{anyhow, ensure, Context, Result};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Duration,
};
use uuid::Uuid;

pub(crate) const DEFAULT_SESSION_SECONDS: u32 = 43_200;

pub(crate) mod attempts;
pub(crate) mod events;
pub(crate) mod audit;
mod platform;
pub(crate) mod jobs;
pub(crate) mod passwords;
pub(super) mod schema;

#[derive(Debug)]
pub(crate) struct Rejected(pub u16, pub &'static str, pub &'static str);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.2)
    }
}
impl std::error::Error for Rejected {}

pub(crate) fn denied() -> anyhow::Error {
    Rejected(403, "forbidden", "当前范围内无此权限").into()
}
pub(crate) fn stale() -> anyhow::Error {
    Rejected(409, "scope_changed", "租户范围已更新，请重新选择").into()
}
pub(crate) fn unauthenticated() -> anyhow::Error {
    Rejected(401, "sign_in_required", "请登录企业知识库").into()
}
pub(crate) fn missing() -> anyhow::Error {
    Rejected(404, "not_found", "当前范围内找不到该资源").into()
}
pub(crate) fn invalid() -> anyhow::Error {
    Rejected(400, "invalid_request", "输入无效").into()
}
pub(crate) fn conflict() -> anyhow::Error {
    Rejected(409, "conflict", "资料已存在或版本已更新").into()
}

pub struct Control {
    pub(crate) data: PathBuf,
    db: Mutex<Connection>,
    // Drop after the database, including its final WAL checkpoint.
    #[cfg(target_os = "linux")]
    maintenance: super::Maintenance,
}

#[derive(Clone, Serialize)]
pub(crate) struct Membership {
    pub tenant_id: String,
    pub member_id: String,
    pub name: String,
    pub role: String,
    pub state: String,
}

#[derive(Clone)]
pub(crate) struct Session {
    pub user_id: String,
    pub login: String,
    pub tenant_id: Option<String>,
    pub member_id: Option<String>,
    pub scope_version: i64,
    pub digest: String,
    pub is_system_admin: bool,
}

#[derive(Clone)]
pub(crate) struct Scope {
    pub session: Session,
    pub tenant_id: String,
    pub member_id: String,
    pub role: String,
    pub acl_version: i64,
    pub api_key_id: Option<String>,
}

impl Scope {
    fn owner(&self) -> Result<()> {
        if self.role == "owner" {
            Ok(())
        } else {
            Err(denied())
        }
    }

    fn administer_members(&self) -> Result<()> {
        if matches!(self.role.as_str(), "owner" | "admin") {
            Ok(())
        } else {
            Err(denied())
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Member {
    id: String,
    login: String,
    role: String,
    state: String,
}

pub(super) fn token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
pub(crate) fn id() -> String {
    Uuid::new_v4().to_string()
}
pub(super) fn digest(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}
pub(crate) fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub(super) fn name(value: &str) -> Result<&str> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 100 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(value)
}

fn password_hash(value: &str) -> Result<String> {
    ensure!(
        (8..=1024).contains(&value.len()),
        "企业口令须为 8–1024 字节"
    );
    let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes()).map_err(|e| anyhow!("{e}"))?;
    Argon2::default()
        .hash_password(value.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| anyhow!("{e}"))
}

fn verify(value: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(value.as_bytes(), &hash)
            .is_ok()
    })
}

pub(crate) fn audit(
    db: &Connection,
    tenant: Option<&str>,
    actor: Option<&str>,
    request: &str,
    action: &str,
    resource: &str,
) -> Result<()> {
    events::Event {
        tenant, actor: actor.map_or(("deployment","local"), |id| ("member",id)),
        request, action, resource, stage:"completed", result:"ok",
    }.insert(db)
}

fn auth(db: &Connection, digest: &str) -> Result<Session> {
    db.query_row(
        "SELECT u.id,u.login,s.tenant_id,s.member_id,s.scope_version,u.is_system_admin
        FROM sessions s JOIN users u ON u.id=s.user_id
        WHERE s.digest=? AND s.expires_at>? AND u.enabled=1 AND u.session_version=s.user_version",
        params![digest, now()],
        |r| {
            Ok(Session {
                user_id: r.get(0)?,
                login: r.get(1)?,
                tenant_id: r.get(2)?,
                member_id: r.get(3)?,
                scope_version: r.get(4)?,
                digest: digest.to_owned(),
                is_system_admin: r.get(5)?,
            })
        },
    )
    .optional()?
    .ok_or_else(unauthenticated)
}

fn scope_identity(db: &Connection, digest: &str, tenant: &str, version: i64) -> Result<Scope> {
    // This identity is created only inside the server for an online-source
    // job. Browser cookies are hashed before reaching this function and can
    // never supply this reserved prefix.
    if let Some(job_id) = digest.strip_prefix("online:") {
        Uuid::parse_str(job_id).map_err(|_| unauthenticated())?;
        let value: Option<(String,String,String,String,String,i64,String,i64)> = db.query_row(
            "SELECT j.tenant_id,j.member_id,j.user_id,u.login,m.role,j.scope_version,f.id,t.acl_version
             FROM enterprise_online_jobs j JOIN users u ON u.id=j.user_id
             JOIN tenant_members m ON m.tenant_id=j.tenant_id AND m.id=j.member_id AND m.user_id=j.user_id
             JOIN tenants t ON t.id=j.tenant_id
             JOIN folders f ON f.tenant_id=j.tenant_id AND f.id=j.folder_id
             WHERE j.id=? AND j.state='active' AND u.enabled=1 AND m.state='active'
             AND m.role IN ('owner','admin','member') AND t.state='active' AND f.state='active'
             AND (j.requires_lan=0 OR EXISTS(SELECT 1 FROM enterprise_network_policy p WHERE p.id=1 AND p.allow_lan_api=1))",
            [job_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?)),
        ).optional()?;
        let (actual_tenant,member_id,user_id,login,role,actual_version,_,acl_version) = value.ok_or_else(denied)?;
        if actual_tenant != tenant || actual_version != version { return Err(stale()); }
        return Ok(Scope { session:Session { user_id,login,tenant_id:Some(actual_tenant.clone()),member_id:Some(member_id.clone()),
            scope_version:actual_version,digest:digest.to_owned(),is_system_admin:false },
            tenant_id:actual_tenant,member_id,role,acl_version,api_key_id:None });
    }
    if let Some(key_digest) = digest.strip_prefix("api:") {
        let value: Option<(String,String,String,String,String,i64,String,i64)> = db.query_row(
            "SELECT k.id,u.id,u.login,k.tenant_id,k.member_id,k.scope_version,m.role,t.acl_version
             FROM enterprise_api_keys k JOIN users u ON u.id=k.user_id
             JOIN tenant_members m ON m.id=k.member_id AND m.tenant_id=k.tenant_id AND m.user_id=k.user_id
             JOIN tenants t ON t.id=k.tenant_id
             WHERE k.digest=? AND k.revoked_at IS NULL AND (k.expires_at IS NULL OR k.expires_at>?)
             AND u.enabled=1 AND m.state='active' AND t.state='active'
             AND EXISTS(SELECT 1 FROM enterprise_api_key_folders f WHERE f.key_id=k.id)",
            params![key_digest,now()], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?)),
        ).optional()?;
        let (id,user_id,login,actual_tenant,member_id,actual_version,role,acl_version) = value.ok_or_else(unauthenticated)?;
        if actual_tenant != tenant || actual_version != version { return Err(stale()); }
        return Ok(Scope { session:Session {user_id,login,tenant_id:Some(actual_tenant.clone()),member_id:Some(member_id.clone()),
            scope_version:actual_version,digest:digest.to_owned(),is_system_admin:false},
            tenant_id:actual_tenant,member_id,role,acl_version,api_key_id:Some(id) });
    }
    let session = auth(db, digest)?;
    if session.tenant_id.as_deref() != Some(tenant) || session.scope_version != version {
        return Err(stale());
    }
    let member_id = session.member_id.clone().ok_or_else(denied)?;
    let (role, acl_version) = db
        .query_row(
            "SELECT m.role,t.acl_version FROM tenant_members m
        JOIN tenants t ON t.id=m.tenant_id
        WHERE m.id=? AND m.tenant_id=? AND m.user_id=? AND m.state='active' AND t.state='active'",
            params![member_id, tenant, session.user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(denied)?;
    Ok(Scope {
        session,
        tenant_id: tenant.to_owned(),
        member_id,
        role,
        acl_version,
        api_key_id: None,
    })
}

fn scope_for_file_operation(
    db: &Connection, digest: &str, tenant: &str, version: i64, operation: Option<&str>,
) -> Result<Scope> {
    let actual = scope_identity(db, digest, tenant, version)?;
    let blocked: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM enterprise_file_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_conversion_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_folder_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_action_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_maintenance_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_folder_delete_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_folder_rename_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_folder_action_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3)
         UNION ALL SELECT 1 FROM enterprise_cli_registration_intents WHERE tenant_id=?1
         AND NOT (member_id=?2 AND operation_id=?3))",
        params![tenant, actual.member_id, operation.unwrap_or("")], |row| row.get(0),
    )?;
    if blocked {
        return Err(Rejected(503, "file_recovery_required", "该知识库有未完成的文件或维护操作，请联系部署者检查并重启服务以完成恢复").into());
    }
    Ok(actual)
}

fn scope(db: &Connection, digest: &str, tenant: &str, version: i64) -> Result<Scope> {
    scope_for_file_operation(db, digest, tenant, version, None)
}

pub(crate) fn bump_acl(db: &Connection, tenant: &str) -> Result<()> {
    db.execute(
        "UPDATE tenants SET acl_version=acl_version+1 WHERE id=?",
        [tenant],
    )?;
    Ok(())
}

fn clear_tenant_sessions(db: &Connection, tenant: &str) -> Result<()> {
    db.execute("UPDATE sessions SET tenant_id=NULL,member_id=NULL,scope_version=scope_version+1 WHERE tenant_id=?", [tenant])?;
    Ok(())
}

pub(crate) fn require_governance(db: &Connection, tenant: &str) -> Result<()> {
    let owner: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM tenant_members m JOIN users u ON u.id=m.user_id
        WHERE m.tenant_id=? AND m.role='owner' AND m.state='active' AND u.enabled=1)",
        [tenant],
        |r| r.get(0),
    )?;
    if !owner {
        return Err(Rejected(409, "owner_required", "须先交接租户 Owner").into());
    }
    let orphan: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM folders f
        WHERE f.tenant_id=? AND f.state IN ('active','pending') AND f.permission_mode='custom'
        AND NOT EXISTS(SELECT 1 FROM folder_permissions p JOIN tenant_members m
        ON m.tenant_id=p.tenant_id AND m.id=p.member_id JOIN users u ON u.id=m.user_id
        WHERE p.folder_id=f.id AND p.tenant_id=f.tenant_id AND p.level=3 AND m.state='active' AND u.enabled=1))",
        [tenant], |r| r.get(0))?;
    if orphan {
        return Err(Rejected(409, "manager_required", "须先交接目录管理权限").into());
    }
    Ok(())
}

impl Control {
    fn connect(data: PathBuf, initialize: bool,
        #[cfg(target_os = "linux")] maintenance: super::Maintenance,
    ) -> Result<Self> {
        let path = data.join("control.sqlite");
        if path.symlink_metadata().is_ok() {
            ensure!(path.symlink_metadata()?.is_file(), "企业控制库路径无效");
        }
        let flags = if initialize {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        };
        let mut db = Connection::open_with_flags(path, flags).context("无法打开企业控制库")?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 0 && initialize {
            db.execute_batch("PRAGMA journal_mode=WAL;")?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            ensure!(!tx.prepare("SELECT 1 FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'")?.exists([])?,
                "已有未标记的控制库，禁止重新初始化");
            tx.execute_batch(schema::DDL)?;
            tx.pragma_update(None, "user_version", schema::VERSION)?;
            tx.commit()?;
        } else {
            ensure!(version != 1, "企业控制库版本为 1，请停服备份后执行 ./app.sh migrate");
            ensure!(version == schema::VERSION, "企业控制库版本不兼容");
            schema::check(&db)?;
            db.execute_batch("PRAGMA journal_mode=WAL;")?;
        }
        Ok(Self {
            data,
            db: Mutex::new(db),
            #[cfg(target_os = "linux")]
            maintenance,
        })
    }

    pub fn open(root: &Path) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let guard = super::Maintenance::shared(root)?;
        let control = Self::connect(mode::enterprise_root(root)?, false,
            #[cfg(target_os = "linux")] guard,
        )?;
        let ready = control.read(|db| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM bootstrap b
            JOIN tenants t ON t.id=b.tenant_id WHERE t.state<>'provisioning')",
                [],
                |r| r.get::<_, bool>(0),
            )
            .map_err(Into::into)
        })?;
        ensure!(ready, "请先完成企业初始化");
        Ok(control)
    }

    pub fn initialize(
        root: &Path,
        login: &str,
        password: &str,
        tenant_name: &str,
        tenant_id: Option<Uuid>,
    ) -> Result<String> {
        Self::initialize_with_admin(root, login, password, tenant_name, tenant_id, false)
    }

    pub fn initialize_with_admin(
        root: &Path,
        login: &str,
        password: &str,
        tenant_name: &str,
        tenant_id: Option<Uuid>,
        system_admin: bool,
    ) -> Result<String> {
        Self::initialize_with_component(root, login, password, tenant_name, tenant_id, system_admin, None)
    }

    pub fn initialize_with_component(
        root: &Path,
        login: &str,
        password: &str,
        tenant_name: &str,
        tenant_id: Option<Uuid>,
        system_admin: bool,
        component: Option<&Path>,
    ) -> Result<String> {
        let login = name(login)?;
        let tenant_name = name(tenant_name)?;
        #[cfg(target_os = "linux")]
        let guard = super::Maintenance::initialize(root)?;
        let hashed = password_hash(password)?;
        let control = Self::connect(mode::prepare_root(root)?, true,
            #[cfg(target_os = "linux")] guard,
        )?;
        let tenant = control.write(|db| {
            let previous = db
                .query_row(
                    "SELECT t.id,t.name,u.login_key,u.password_hash,t.state FROM bootstrap b
                JOIN tenants t ON t.id=b.tenant_id JOIN users u ON u.id=b.owner_user_id",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((tid, stored_name, key, hash, state)) = previous {
                ensure!(
                    stored_name == tenant_name
                        && key == login.to_lowercase()
                        && verify(password, &hash)
                        && tenant_id.is_none_or(|specified| specified.to_string() == tid),
                    "初始化与先前登记不符"
                );
                if system_admin {
                    let active: bool = db.query_row("SELECT u.enabled FROM users u JOIN bootstrap b ON b.owner_user_id=u.id WHERE b.id=1", [], |row| row.get(0))?;
                    if !active {
                        return Err(Rejected(409, "account_disabled", "请先启用该账号").into());
                    }
                    let changed = db.execute("UPDATE users SET is_system_admin=1,session_version=session_version+1
                        WHERE id=(SELECT owner_user_id FROM bootstrap WHERE id=1) AND enabled=1 AND is_system_admin=0", [])?;
                    if changed == 1 {
                        let owner: String = db.query_row("SELECT owner_user_id FROM bootstrap WHERE id=1", [], |row| row.get(0))?;
                        db.execute("DELETE FROM sessions WHERE user_id=?", [&owner])?;
                        audit(db, None, None, &id(), "system_admin_granted", &owner)?;
                    }
                }
                return Ok((tid, state == "provisioning"));
            }
            let uid = id();
            let tid = tenant_id.map_or_else(id, |uuid| uuid.to_string());
            db.execute(
                "INSERT INTO users(id,login,login_key,password_hash,is_system_admin) VALUES(?,?,?,?,?)",
                params![uid, login, login.to_lowercase(), hashed, system_admin],
            )?;
            if system_admin {
                audit(db, None, None, &id(), "system_admin_granted", &uid)?;
            }
            Self::new_tenant(db, &tid, tenant_name, &uid)?;
            db.execute("INSERT INTO bootstrap VALUES(1,?,?)", params![tid, uid])?;
            Ok((tid, true))
        })?;
        if tenant.1 {
            control.provision(&tenant.0)?;
        }
        if let Some(bundle) = component {
            control.ensure_bundled_docling(bundle)?;
        }
        #[cfg(target_os = "linux")]
        control.maintenance.finish()?;
        Ok(tenant.0)
    }

    fn new_tenant(db: &Connection, tenant: &str, label: &str, user: &str) -> Result<()> {
        db.execute(
            "INSERT INTO tenants(id,name,state) VALUES(?,?,'provisioning')",
            params![tenant, label],
        )?;
        db.execute(
            "INSERT INTO tenant_members(id,tenant_id,user_id,role,state,joined_at)
            VALUES(?,?,?,'owner','active',?)",
            params![id(), tenant, user, now()],
        )?;
        Ok(())
    }

    fn provision(&self, tenant: &str) -> Result<()> {
        let data = mode::prepare_tenant(&self.data, tenant)?;
        crate::store::Store::open_enterprise(&data, tenant)?;
        self.write(|db| {
            require_governance(db, tenant)?;
            if db.execute(
                "UPDATE tenants SET state='active' WHERE id=? AND state='provisioning'",
                [tenant],
            )? == 1
            {
                audit(db, Some(tenant), None, &id(), "tenant_ready", tenant)?;
            }
            Ok(())
        })
    }

    pub fn add_user(&self, login: &str, password: &str) -> Result<String> {
        let login = name(login)?;
        let hash = password_hash(password)?;
        let user = id();
        self.write(|db| {
            db.execute(
                "INSERT INTO users(id,login,login_key,password_hash) VALUES(?,?,?,?)",
                params![user, login, login.to_lowercase(), hash],
            )?;
            audit(db, None, None, &id(), "user_created", &user)?;
            Ok(user)
        })
    }

    pub fn create_tenant(&self, tenant: Uuid, label: &str, owner: &str) -> Result<()> {
        let tenant = tenant.to_string();
        let label = name(label)?;
        self.write(|db| {
            let uid = enabled_user(db, owner)?;
            let existing = db.query_row("SELECT t.name,m.user_id,t.state FROM tenants t
                LEFT JOIN tenant_members m ON m.tenant_id=t.id AND m.role='owner' AND m.state='active'
                WHERE t.id=?", [&tenant], |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,String>(2)?))).optional()?;
            if let Some((stored_name, owner_id, state))=existing {
                ensure!(stored_name==label && owner_id.as_deref()==Some(&uid) && state!="paused", "租户标识已使用");
                return Ok(());
            }
            Self::new_tenant(db, &tenant, label, &uid)
        })?;
        self.provision(&tenant)
    }

    pub fn set_user_enabled(&self, login: &str, enabled: bool) -> Result<Vec<String>> {
        self.write(|db| {
            let user: String=db.query_row("SELECT id FROM users WHERE login_key=?", [name(login)?.to_lowercase()], |r| r.get(0)).optional()?.ok_or_else(missing)?;
            if !enabled { platform::protect_last_admin(db, &user)?; }
            if db.execute("UPDATE users SET enabled=?,session_version=session_version+1 WHERE id=? AND enabled<>?",
                params![enabled,user,enabled])? == 0 {return Ok(Vec::new());}
            db.execute("DELETE FROM sessions WHERE user_id=?", [&user])?;
            if !enabled {
                passwords::secure(db,&user)?;
            }
            let mut paused = Vec::new();
            let tenants = db.prepare("SELECT DISTINCT t.id FROM tenants t JOIN tenant_members m
                ON m.tenant_id=t.id WHERE m.user_id=? AND t.state='active'")?
                .query_map([&user],|r| r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            for tid in tenants {
                bump_acl(db, &tid)?;
                if let Err(error)=require_governance(db,&tid) {
                    if error.downcast_ref::<Rejected>().is_none() { return Err(error); }
                    db.execute("UPDATE tenants SET state='paused' WHERE id=?", [&tid])?;
                    jobs::stop_for(db,&tid,None,"tenant")?;
                    clear_tenant_sessions(db,&tid)?;
                    audit(db,Some(&tid),None,&id(),"tenant_paused",&tid)?;
                    paused.push(tid);
                }
            }
            audit(db,None,None,&id(),if enabled {"user_unfrozen"} else {"user_frozen"},&user)?;
            Ok(paused)
        })
    }

    pub fn recover_tenant(
        &self,
        tenant: Uuid,
        owner: &str,
        managers: &[(Uuid, String)],
    ) -> Result<()> {
        let tid = tenant.to_string();
        self.write(|db| {
            let state = db
                .query_row("SELECT state FROM tenants WHERE id=?", [&tid], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
                .ok_or_else(missing)?;
            ensure!(state == "paused", "只有暂停的租户可以恢复");
            let member = active_member_for(db, &tid, owner)?;
            db.execute(
                "UPDATE tenant_members SET role='admin' WHERE tenant_id=? AND state='active'
                AND role='owner' AND id<>?",
                params![tid, member],
            )?;
            db.execute(
                "UPDATE tenant_members SET role='owner' WHERE id=?",
                [&member],
            )?;
            for (folder, manager) in managers {
                let folder = folder.to_string();
                let member = active_member_for(db, &tid, manager)?;
                let valid = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM folders WHERE tenant_id=? AND id=?
                    AND state IN ('pending','active') AND permission_mode='custom')",
                    params![tid, folder],
                    |r| r.get::<_, bool>(0),
                )?;
                if !valid {
                    return Err(missing());
                }
                db.execute(
                    "INSERT INTO folder_permissions(tenant_id,folder_id,principal,member_id,level)
                    VALUES(?,?,'user',?,3) ON CONFLICT DO UPDATE SET level=3",
                    params![tid, folder, member],
                )?;
                audit(
                    db,
                    Some(&tid),
                    None,
                    &id(),
                    "directory_manager_recovered",
                    &folder,
                )?;
            }
            require_governance(db, &tid)?;
            clear_tenant_sessions(db, &tid)?;
            db.execute(
                "UPDATE tenants SET state='active',acl_version=acl_version+1 WHERE id=?",
                [&tid],
            )?;
            audit(db, Some(&tid), None, &id(), "tenant_recovered", &member)
        })
    }

    pub fn configure_model(
        &self,
        tenant: Uuid,
        kind: &str,
        url: &str,
        model: &str,
        key: &str,
    ) -> Result<()> {
        ensure!(
            matches!(kind, "answer" | "jev"),
            "模型用途应为 answer 或 jev"
        );
        let tenant = tenant.to_string();
        let url = reqwest::Url::parse(url)?;
        ensure!(
            url.scheme() == "https"
                || url
                    .host_str()
                    .is_some_and(|host| matches!(host, "127.0.0.1" | "localhost" | "[::1]")),
            "请使用 HTTPS 模型服务地址"
        );
        ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "模型服务地址格式无效"
        );
        ensure!(
            !key.trim().is_empty() && key.len() <= 4096,
            "请输入模型凭证"
        );
        let model = name(model)?;
        self.write(|db| {
            let active = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM tenants WHERE id=? AND state='active')",
                [&tenant],
                |r| r.get::<_, bool>(0),
            )?;
            if !active {
                return Err(missing());
            }
            let path = mode::tenant_path(&self.data, &tenant)?;
            let store = crate::store::Store::open_enterprise(&path, &tenant)?;
            let mut settings = store.settings()?;
            let config = if kind == "answer" {
                &mut settings.answer
            } else {
                &mut settings.jev
            };
            config.url = url.to_string().trim_end_matches('/').into();
            config.model = model.to_owned();
            config.models = vec![model.to_owned()];
            config.auth_mode = sag_protocol::types::ModelAuthMode::Bearer;
            crate::models::save_secret(&path, kind, key)?;
            store.save_settings(&settings)?;
            bump_acl(db, &tenant)?;
            audit(db, Some(&tenant), None, &id(), "model_configured", kind)
        })
    }

    pub fn configure_excel(&self, tenant: Uuid, include_hidden_rows: bool) -> Result<()> {
        let tenant = tenant.to_string();
        let _instance = crate::cli_service::lock_instance(&self.data)?;
        self.write(|db| {
            let active: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM tenants WHERE id=? AND state='active')",
                [&tenant],
                |row| row.get(0),
            )?;
            if !active {
                return Err(missing());
            }
            let path = mode::tenant_path(&self.data, &tenant)?;
            let store = crate::store::Store::open_enterprise(&path, &tenant)?;
            let mut settings = store.settings()?;
            settings.index_hidden_excel_rows = Some(include_hidden_rows);
            if store.save_client_settings(&settings)? {
                bump_acl(db, &tenant)?;
                audit(
                    db,
                    Some(&tenant),
                    None,
                    &id(),
                    "excel_index_configured",
                    &tenant,
                )?;
            }
            Ok(())
        })
    }

    pub fn import_docling_component(&self, component: &Path) -> Result<()> {
        let _instance = crate::cli_service::lock_instance(&self.data)?;
        self.install_docling_component_locked(component)
    }

    /// The default enterprise deployment must not silently run without its
    /// shared document conversion component.
    pub fn require_docling_component(&self) -> Result<()> {
        crate::docling_component::active(&self.data.join("docling"))
            .context("平台文档组件不可用，请使用包含 Docling 的企业部署包或先由部署者安装")?;
        Ok(())
    }

    /// A packaged deployment activates its bundled component once. A changed
    /// bundle never silently replaces a component selected by the operator.
    pub fn ensure_bundled_docling(&self, component: &Path) -> Result<()> {
        let _instance = crate::cli_service::lock_instance(&self.data)?;
        let bundled = crate::docling_component::read_control(&component.join("manifest.json"),
            16 * 1024 * 1024, "随包组件清单")?;
        if let Ok(active) = crate::docling_component::active(&self.data.join("docling")) {
            let installed = crate::docling_component::read_control(&active.root.join("manifest.json"),
                16 * 1024 * 1024, "已安装组件清单")?;
            ensure!(Sha256::digest(&bundled) == Sha256::digest(&installed),
                "随包文档组件与已安装组件不同，请停服务后由部署者明确更新");
            return Ok(());
        }
        self.install_docling_component_locked(component)
    }

    fn install_docling_component_locked(&self, component: &Path) -> Result<()> {
        ensure!(component.join("manifest.json").is_file(), "请选择包含 manifest.json 的完整离线组件目录");
        let converter = std::sync::Arc::new(crate::docling::Docling::new(&self.data));
        converter.replace_component(component.to_path_buf(), Default::default())?;
        self.wait_for_docling(&converter, sag_protocol::DoclingProfile::Documents)?;
        self.write(|db| {
            audit(db, None, None, &id(), "docling_component_imported", "platform")
        })
    }

    pub fn install_docling_media(&self) -> Result<()> {
        let _instance = crate::cli_service::lock_instance(&self.data)?;
        let converter = std::sync::Arc::new(crate::docling::Docling::new(&self.data));
        let profile = sag_protocol::DoclingProfile::Media;
        ensure!(!converter.has_profile(profile), "平台已安装音视频组件");
        converter.start_profiles(vec![profile], Default::default())?;
        self.wait_for_docling(&converter, profile)?;
        self.write(|db| {
            audit(db, None, None, &id(), "docling_media_installed", "platform")
        })
    }

    fn wait_for_docling(&self, converter: &crate::docling::Docling, profile: sag_protocol::DoclingProfile) -> Result<()> {
        loop {
            let status = converter.status();
            if !status.running {
                if let Some(error) = status.error { anyhow::bail!("组件安装失败：{error}"); }
                ensure!(converter.has_profile(profile), "组件尚未安装完成");
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    pub fn uninstall_docling_component(&self) -> Result<()> {
        let _instance = crate::cli_service::lock_instance(&self.data)?;
        crate::docling::Docling::new(&self.data).uninstall()?;
        self.write(|db| {
            audit(db, None, None, &id(), "docling_component_uninstalled", "platform")
        })
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let db = self.db.lock().map_err(|_| anyhow!("企业控制库暂不可用"))?;
        f(&db)
    }

    pub(crate) fn write<T>(&self, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut db = self.db.lock().map_err(|_| anyhow!("企业控制库暂不可用"))?;
        Self::transaction(&mut db, f)
    }

    fn transaction<T>(db: &mut Connection, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        events::commit(tx, f)
    }

    // Publish a successful verification in commit order, before releasing the DB lock.
    fn write_verified<T>(&self, attempt: attempts::Attempt, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut db = self.db.lock().map_err(|_| anyhow!("企业控制库暂不可用"))?;
        let value = Self::transaction(&mut db, f)?;
        attempt.finish(true);
        Ok(value)
    }

    #[cfg(test)]
    pub(crate) fn sign_in(&self, login: &str, password: &str) -> Result<String> {
        self.login(std::sync::Arc::new(attempts::Gate::default()).begin(login)?, password, &id(), None, DEFAULT_SESSION_SECONDS)
    }

    pub(crate) fn login(&self, attempt: attempts::Attempt, password: &str, request:&str, previous:Option<&str>, ttl_seconds: u32) -> Result<String> {
        let found = self.read(|db| {
            db.query_row(
                "SELECT id,password_hash,session_version,enabled FROM users
            WHERE login_key=?",
                [attempt.key()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(Into::into)
        })?;
        static DUMMY: OnceLock<String> = OnceLock::new();
        let hash = found
            .as_ref()
            .map(|entry| entry.1.as_str())
            .unwrap_or_else(|| {
                DUMMY
                    .get_or_init(|| password_hash("unused-password").expect("valid dummy password"))
            });
        let valid = verify(password, hash);
        if let Some((user,_,_,_))=&found {
            events::identify(request,None,"user",user,valid);
        }
        let Some((user, _, version, _)) = found.filter(|entry| valid && entry.3) else {
            attempt.finish(false);
            return Err(unauthenticated());
        };
        let key = token();
        let time = now();
        self.write_verified(attempt, |db| {
            db.execute("DELETE FROM sessions WHERE expires_at<=?", [time])?;
            if db.execute("INSERT INTO sessions(digest,user_id,user_version,expires_at)
                SELECT ?,id,session_version,? FROM users WHERE id=? AND session_version=? AND enabled=1",
                params![digest(&key), time + i64::from(ttl_seconds),user,version])? != 1 { return Err(unauthenticated()); }
            if let Some(old)=previous {
                db.execute("DELETE FROM sessions WHERE digest=?", [digest(old)])?;
            }
            events::Event{tenant:None,actor:("user",&user),request,action:"login",resource:"",
                stage:"authentication",result:"ok"}.insert(db)
        })?;
        Ok(key)
    }

    pub(crate) fn session(&self, token: &str) -> Result<Session> {
        self.read(|db| auth(db, &digest(token)))
    }

    pub(crate) fn sign_out(&self, token: &str) -> Result<()> {
        self.write(|db| {
            db.execute("DELETE FROM sessions WHERE digest=?", [digest(token)])?;
            Ok(())
        })
    }

    pub(crate) fn memberships(&self, session: &Session) -> Result<Vec<Membership>> {
        self.read(|db| {
            let active=auth(db,&session.digest)?;
            let mut stmt=db.prepare("SELECT t.id,m.id,t.name,m.role,m.state FROM tenant_members m
                JOIN tenants t ON t.id=m.tenant_id WHERE m.user_id=? AND m.state IN ('active','invited')
                AND t.state='active' ORDER BY t.name,t.id")?;
            let items=stmt.query_map([active.user_id],|r| Ok(Membership {tenant_id:r.get(0)?,member_id:r.get(1)?,
                name:r.get(2)?,role:r.get(3)?,state:r.get(4)?}))?.collect::<rusqlite::Result<_>>()?;
            Ok(items)
        })
    }

    pub(crate) fn switch(&self, session: &Session, tenant: &str, expected: i64) -> Result<()> {
        self.write(|db| {
            let active=auth(db,&session.digest)?;
            if active.scope_version!=expected { return Err(stale()); }
            let member: String=db.query_row("SELECT m.id FROM tenant_members m JOIN tenants t ON t.id=m.tenant_id
                WHERE m.tenant_id=? AND m.user_id=? AND m.state='active' AND t.state='active'",
                params![tenant,active.user_id],|r|r.get(0)).optional()?.ok_or_else(denied)?;
            db.execute("UPDATE sessions SET tenant_id=?,member_id=?,scope_version=scope_version+1 WHERE digest=?",
                params![tenant,member,session.digest])?;
            Ok(())
        })
    }

    pub(crate) fn accept(&self, session: &Session, member: &str, request: &str) -> Result<()> {
        self.write(|db| {
            let active=auth(db,&session.digest)?;
            let (tenant,state):(String,String)=db.query_row("SELECT m.tenant_id,m.state FROM tenant_members m
                JOIN tenants t ON t.id=m.tenant_id WHERE m.id=? AND m.user_id=? AND t.state='active'",
                params![member,active.user_id], |r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or_else(missing)?;
            if state=="active" { return Ok(()); }
            if state!="invited" { return Err(missing()); }
            db.execute("UPDATE tenant_members SET state='active',joined_at=? WHERE id=?",params![now(),member])?;
            bump_acl(db,&tenant)?;
            audit(db,Some(&tenant),Some(member),request,"membership_accepted",member)
        })
    }

    pub(crate) fn scope(&self, session: &Session, tenant: &str, version: i64) -> Result<Scope> {
        self.read(|db| scope(db, &session.digest, tenant, version))
    }

    pub(crate) fn online_scope(&self, job: &str) -> Result<Scope> {
        self.read(|db| {
            let (tenant, version): (String,i64) = db.query_row(
                "SELECT tenant_id,scope_version FROM enterprise_online_jobs WHERE id=? AND state='active'",
                [job], |row| Ok((row.get(0)?,row.get(1)?))).optional()?.ok_or_else(denied)?;
            scope(db, &format!("online:{job}"), &tenant, version)
        })
    }

    pub(crate) fn api_key_scope(&self, secret: &str, request: &str, action: &str) -> Result<Scope> {
        if !secret.starts_with("sag_") || secret.len() != 68 || !secret[4..].bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(unauthenticated());
        }
        let key_digest = digest(secret);
        self.write(|db| {
            let identity: Option<(String,i64)> = db.query_row(
                "SELECT tenant_id,scope_version FROM enterprise_api_keys WHERE digest=?",
                [&key_digest],|row|Ok((row.get(0)?,row.get(1)?)),
            ).optional()?;
            let (tenant,version) = identity.ok_or_else(unauthenticated)?;
            let caller = scope(db,&format!("api:{key_digest}"),&tenant,version)?;
            let id = caller.api_key_id.as_ref().ok_or_else(unauthenticated)?;
            db.execute("UPDATE enterprise_api_keys SET last_used_at=? WHERE id=?",params![now(),id])?;
            events::identify(request,Some(&tenant),"api_key",id,false);
            events::Event{tenant:Some(&tenant),actor:("api_key",id),request,action,
                resource:&caller.member_id,stage:"authentication",result:"ok"}.insert(db)?;
            Ok(caller)
        })
    }

    /// Authorization and the published change share the same control transaction.
    pub(crate) fn write_scoped<T>(
        &self,
        caller: &Scope,
        f: impl FnOnce(&Transaction<'_>, &Scope) -> Result<T>,
    ) -> Result<T> {
        if caller.api_key_id.is_some() { return Err(denied()); }
        self.write(|db| {
            let actual = scope(
                db,
                &caller.session.digest,
                &caller.tenant_id,
                caller.session.scope_version,
            )?;
            if actual.acl_version != caller.acl_version {
                return Err(stale());
            }
            f(db, &actual)
        })
    }

    pub(crate) fn write_scoped_file_operation<T>(
        &self,
        caller: &Scope,
        operation: &str,
        f: impl FnOnce(&Transaction<'_>, &Scope) -> Result<T>,
    ) -> Result<T> {
        if caller.api_key_id.is_some() { return Err(denied()); }
        self.write(|db| {
            let actual = scope_for_file_operation(db, &caller.session.digest, &caller.tenant_id,
                caller.session.scope_version, Some(operation))?;
            if actual.acl_version != caller.acl_version { return Err(stale()); }
            f(db, &actual)
        })
    }

    /// Keep a live file operation's intent private until its publication
    /// ends. The first transaction still commits so startup recovery can see
    /// the intent if the process stops between the two databases.
    pub(crate) fn write_upload<T>(
        &self,
        caller: &Scope,
        operation: &str,
        prepare: impl FnOnce(&Transaction<'_>, &Scope) -> Result<(T, bool)>,
        publish: impl FnOnce(&Transaction<'_>, &Scope, &T) -> Result<()>,
    ) -> Result<(T, bool)> {
        if caller.api_key_id.is_some() { return Err(denied()); }
        let authority = |db: &Connection, operation| {
            let actual = scope_for_file_operation(db, &caller.session.digest, &caller.tenant_id,
                caller.session.scope_version, operation)?;
            if actual.acl_version != caller.acl_version { return Err(stale()); }
            Ok(actual)
        };
        let mut db = self.db.lock().map_err(|_| anyhow!("企业控制库暂不可用"))?;
        let (prepared, needs_publication) =
            Self::transaction(&mut db, |tx| prepare(tx, &authority(tx, None)?))?;
        if needs_publication {
            Self::transaction(&mut db, |tx| publish(tx, &authority(tx, Some(operation))?, &prepared))?;
        }
        Ok((prepared, needs_publication))
    }

    pub(crate) fn read_scoped<T>(
        &self,
        caller: &Scope,
        f: impl FnOnce(&Connection, &Scope) -> Result<T>,
    ) -> Result<T> {
        self.read(|db| {
            let actual = scope(
                db,
                &caller.session.digest,
                &caller.tenant_id,
                caller.session.scope_version,
            )?;
            if actual.acl_version != caller.acl_version {
                return Err(stale());
            }
            f(db, &actual)
        })
    }

    pub(crate) fn members(&self, caller: &Scope) -> Result<Vec<Member>> {
        self.read(|db| {
            let active=scope(db,&caller.session.digest,&caller.tenant_id,caller.session.scope_version)?;
            active.administer_members()?;
            let mut stmt=db.prepare("SELECT m.id,u.login,m.role,m.state FROM tenant_members m
                JOIN users u ON u.id=m.user_id WHERE m.tenant_id=? AND m.state<>'ended' ORDER BY u.login")?;
            let rows=stmt.query_map([&active.tenant_id],|r|Ok(Member {id:r.get(0)?,login:r.get(1)?,role:r.get(2)?,state:r.get(3)?}))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    }

    pub(crate) fn invite(&self, caller: &Scope, login: &str, request: &str) -> Result<String> {
        self.write_scoped(caller,|db,auth| {
            auth.administer_members()?;
            let user=enabled_user(db,login)?;
            if let Some(existing)=db.query_row("SELECT id FROM tenant_members WHERE tenant_id=? AND user_id=? AND state IN ('active','invited')",
                params![auth.tenant_id,user],|r|r.get::<_,String>(0)).optional()? { return Ok(existing); }
            let member=id();
            db.execute("INSERT INTO tenant_members(id,tenant_id,user_id,role,state) VALUES(?,?,?,'member','invited')",
                params![member,auth.tenant_id,user])?;
            audit(db,Some(&auth.tenant_id),Some(&auth.member_id),request,"member_invited",&member)?;
            Ok(member)
        })
    }

    pub(crate) fn edit_member(
        &self,
        caller: &Scope,
        target: &str,
        action: &str,
        request: &str,
    ) -> Result<()> {
        self.write_scoped(caller,|db,auth| {
            let (role,state,enabled):(String,String,bool)=db.query_row("SELECT m.role,m.state,u.enabled
                FROM tenant_members m JOIN users u ON u.id=m.user_id WHERE m.tenant_id=? AND m.id=? AND m.state<>'ended'",
                params![auth.tenant_id,target],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or_else(missing)?;
            match action {
                "admin" | "member" => {
                    auth.owner()?;
                    if state!="active" || !enabled || role=="owner" { return Err(denied()); }
                    db.execute("UPDATE tenant_members SET role=? WHERE id=?",params![action,target])?;
                    if action == "member" && role!="member" {
                        jobs::stop_for(db,&auth.tenant_id,Some(target),"role")?;
                    } else if action!=role {
                        db.execute("UPDATE enterprise_online_jobs SET scope_version=scope_version+1 WHERE tenant_id=? AND member_id=?",params![auth.tenant_id,target])?;
                    }
                }
                "owner" => {
                    auth.owner()?;
                    if target==auth.member_id || state!="active" || !enabled { return Err(denied()); }
                    db.execute("UPDATE tenant_members SET role='admin' WHERE id=?",[&auth.member_id])?;
                    db.execute("UPDATE tenant_members SET role='owner' WHERE id=?",[target])?;
                    db.execute("UPDATE enterprise_online_jobs SET scope_version=scope_version+1 WHERE tenant_id=? AND member_id IN (?,?)", params![auth.tenant_id,auth.member_id,target])?;
                }
                "remove" => {
                    if target!=auth.member_id {
                        auth.administer_members()?;
                        if auth.role=="admin" && role!="member" { return Err(denied()); }
                    }
                    if role=="owner" { return Err(Rejected(409,"owner_required","须先交接租户 Owner").into()); }
                    db.execute("UPDATE tenant_members SET state='ended',left_at=? WHERE id=?",params![now(),target])?;
                    db.execute("UPDATE enterprise_api_keys SET revoked_at=? WHERE tenant_id=? AND member_id=? AND revoked_at IS NULL",params![now(),auth.tenant_id,target])?;
                    jobs::stop_for(db,&auth.tenant_id,Some(target),"ended")?;
                    db.execute("DELETE FROM folder_permissions WHERE tenant_id=? AND member_id=?",params![auth.tenant_id,target])?;
                    db.execute("UPDATE sessions SET tenant_id=NULL,member_id=NULL,scope_version=scope_version+1 WHERE member_id=?", [target])?;
                }
                _ => return Err(invalid()),
            }
            require_governance(db,&auth.tenant_id)?;
            bump_acl(db,&auth.tenant_id)?;
            audit(db,Some(&auth.tenant_id),Some(&auth.member_id),request,action,target)
        })
    }
}

fn enabled_user(db: &Connection, login: &str) -> Result<String> {
    db.query_row(
        "SELECT id FROM users WHERE login_key=? AND enabled=1",
        [name(login)?.to_lowercase()],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(missing)
}

fn active_member_for(db: &Connection, tenant: &str, login: &str) -> Result<String> {
    let user = enabled_user(db, login)?;
    db.query_row(
        "SELECT id FROM tenant_members WHERE tenant_id=? AND user_id=? AND state='active'",
        params![tenant, user],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(missing)
}
