//! Enterprise authorization and managed publication for the existing online
//! connectors. Connector downloads are private until each file is published
//! through the same folder and revision checks used by browser uploads.
use super::{control, guarded, CancellationToken, Http, Scope};
use crate::{enterprise::library::{FolderCreation, Replacement, Upload}, online_import, service::Service};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, OptionalExtension};
use sag_protocol::online_import::{Action, ApifyAction, Platform, Source};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, io::{Read, Write}, path::{Path, PathBuf}, sync::Arc, time::Duration};
use uuid::Uuid;
use walkdir::WalkDir;

fn require_available(platform: Platform) -> Result<()> {
    if matches!(platform, Platform::Feishu | Platform::Lark) {
        return Err(control::Rejected(403, "source_unavailable", "企业版暂未开放飞书和 Lark 数据源").into());
    }
    Ok(())
}

fn binding(http: &Http, caller: &Scope, id: &str) -> Result<(String, bool)> {
    Uuid::parse_str(id).map_err(|_| control::invalid())?;
    let (folder, enabled): (String, bool) = http.control.read_scoped(caller, |db, scope| {
        let (folder, enabled, member): (String,bool,String) = db.query_row(
            "SELECT folder_id,state='active',member_id FROM enterprise_online_jobs WHERE id=? AND tenant_id=?",
            params![id,scope.tenant_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
            .optional()?.ok_or_else(control::missing)?;
        if member != scope.member_id && !matches!(scope.role.as_str(), "owner" | "admin") {
            return Err(control::missing());
        }
        Ok((folder,enabled))
    })?;
    http.library.writable_folder(&http.control, caller, &folder)?;
    Ok((folder, enabled))
}

pub(super) fn scope_changed(error: &anyhow::Error) -> bool {
    error.downcast_ref::<control::Rejected>().is_some_and(|error| error.1 == "scope_changed")
}

fn authorize_job(http: &Http, id: &str, version: i64) -> Result<(Scope, String)> {
    for _ in 0..8 {
        let result: Result<(Scope,String)> = (|| {
            let scope = http.control.online_scope(id)?;
            ensure!(scope.session.scope_version == version, "数据源授权已变更，请重新运行");
            let (folder, active) = binding(http, &scope, id)?;
            ensure!(active, "数据源授权已停止");
            let service = http.library.service(&http.control, &scope)?;
            let (source, _) = online_import::source(&service.store, id)?;
            if source.api.as_ref().is_some_and(|config| config.request.allow_lan) {
                check_lan(http, &scope)?;
            }
            Ok((scope, folder))
        })();
        match result {
            Err(error) if scope_changed(&error) => continue,
            result => return result,
        }
    }
    Err(control::stale())
}

fn check_lan(http: &Http, caller: &Scope) -> Result<()> {
    http.control.read_scoped(caller, |db, _| {
        let allow: bool = db.query_row("SELECT allow_lan_api FROM enterprise_network_policy WHERE id=1", [], |r| r.get(0))?;
        if allow { Ok(()) } else { Err(control::Rejected(403,"lan_api_disabled","内网 API 访问尚未由系统管理员开通").into()) }
    })
}

fn staging_root(service: &Service) -> Result<PathBuf> {
    let path = service.data_dir.join(".online-staging");
    match fs::create_dir(&path) {
        Ok(()) => {
            #[cfg(unix)] {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    ensure!(fs::symlink_metadata(&path)?.is_dir() && path.canonicalize()? == path,
        "数据源暂存目录不可用");
    Ok(path)
}

fn stage_path(service: &Service, source: &sag_protocol::online_import::Source) -> Result<PathBuf> {
    let base = staging_root(service)?;
    let path = PathBuf::from(&source.directory);
    ensure!(path.parent() == Some(base.as_path()) && path.file_name().is_some(), "数据源暂存路径无效");
    match fs::symlink_metadata(&path) {
        Ok(metadata) => ensure!(metadata.is_dir() && path.canonicalize()? == path, "数据源暂存路径不可用"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(error.into()),
    }
    Ok(path)
}

fn project_source(value: &mut Value, folder: &str, service: &Service) -> Result<()> {
    let source: sag_protocol::online_import::Source = serde_json::from_value(value.clone())?;
    let path = stage_path(service, &source)?;
    let name = path.file_name().and_then(|s| s.to_str()).context("数据源目录名称无效")?;
    let object = value.as_object_mut().context("数据源格式无效")?;
    object.insert("directory".into(), json!(folder));
    object.insert("_enterprise_source_name".into(), json!(name));
    Ok(())
}

pub(super) fn operation_id(parts: &[&str]) -> Uuid {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    let digest = hash.finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

fn commit_source(http: &Http, caller: &Scope, service: &Service, folder: &str, request: &str,
    source: &Source, token: Option<&str>, next: Option<i64>) -> Result<()> {
    stage_path(service, source)?;
    http.control.write_scoped(caller, |db, scope| {
        let requires_lan = source.api.as_ref().is_some_and(|config| config.request.allow_lan);
        if requires_lan {
            let allowed: bool = db.query_row("SELECT allow_lan_api FROM enterprise_network_policy WHERE id=1", [], |r| r.get(0))?;
            if !allowed { return Err(control::Rejected(403,"lan_api_disabled","内网 API 访问尚未由系统管理员开通").into()); }
        }
        let changed = db.execute("INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,requires_lan,state)
            VALUES(?,?,?,?,?,?,'active') ON CONFLICT(id) DO UPDATE SET member_id=excluded.member_id,
            user_id=excluded.user_id,requires_lan=excluded.requires_lan,scope_version=enterprise_online_jobs.scope_version+1,state='active'
            WHERE enterprise_online_jobs.tenant_id=excluded.tenant_id AND enterprise_online_jobs.folder_id=excluded.folder_id AND enterprise_online_jobs.state='active' AND enterprise_online_jobs.member_id=excluded.member_id",
            params![source.id,scope.tenant_id,scope.member_id,scope.session.user_id,folder,requires_lan])?;
        if changed != 1 { return Err(control::denied()); }
        crate::models::save_online_secret(&service.data_dir, &source.id, token)?;
        service.store.connection().execute("INSERT INTO online_sources(id,config,next_at) VALUES(?1,?2,?3)
            ON CONFLICT(id) DO UPDATE SET config=excluded.config,next_at=excluded.next_at",
            params![source.id,serde_json::to_string(source)?,next])?;
        control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"online_source_saved",&source.id)?;
        Ok(())
    })
}

fn remove_source(http: &Http, caller: &Scope, service: &Service, id: &str, request: &str) -> Result<()> {
    http.control.write_scoped(caller, |db, scope| {
        db.execute("DELETE FROM enterprise_online_jobs WHERE id=? AND tenant_id=?", params![id,scope.tenant_id])?;
        crate::models::save_online_secret(&service.data_dir, id, None)?;
        service.store.connection().execute("DELETE FROM online_sources WHERE id=?", [id])?;
        control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"online_source_removed",id)?;
        Ok(())
    })
}

pub(super) fn safe_name(name: &str) -> Result<()> {
    ensure!(!name.is_empty() && !name.starts_with('.') && !name.ends_with('.')
        && name.len() <= 255 && name.trim() == name
        && !name.chars().any(|ch| ch.is_control() || "<>:\"/\\|?*".contains(ch)),
        "数据源中存在企业目录不支持的名称：{name}");
    Ok(())
}

fn folder_for(http: &Http, id: &str, version: i64, parent: &str, name: &str, relative: &str) -> Result<String> {
    safe_name(name)?;
    for _ in 0..8 {
        let (scope, _) = authorize_job(http, id, version)?;
        match http.library.create(&http.control, &scope, FolderCreation {
            operation_id: operation_id(&["online-folder",id,relative]),
            parent_id: Some(parent.into()), name: name.into(), manager_id: None,
        }, &format!("online:{id}")) {
            Err(error) if scope_changed(&error) => continue,
            result => return result,
        }
    }
    Err(control::stale())
}

fn stage_file(http: &Http, id: &str, version: i64, folder: &str, path: &Path,
    cancel: &CancellationToken) -> Result<(tempfile::NamedTempFile,String)> {
    let mut staged = None;
    for _ in 0..8 {
        let (scope, _) = authorize_job(http, id, version)?;
        match http.library.staging(&http.control, &scope, folder) {
            Ok(file) => { staged=Some(file); break; }
            Err(error) if scope_changed(&error) => continue,
            Err(error) => return Err(error),
        }
    }
    let staged = staged.ok_or_else(control::stale)?;
    copy_staged(staged,path,cancel)
}

pub(super) fn copy_staged(mut staged: tempfile::NamedTempFile, path: &Path,
    cancel: &CancellationToken) -> Result<(tempfile::NamedTempFile,String)> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut input = options.open(path)?;
    let before = input.metadata()?;
    ensure!(before.is_file(), "数据源文件已更改");
    let mut hash = Sha256::new();
    let mut bytes = vec![0u8; 1024 * 1024];
    loop {
        ensure!(!cancel.is_cancelled(), "同步已取消");
        let n = input.read(&mut bytes)?;
        if n == 0 { break; }
        hash.update(&bytes[..n]);
        staged.write_all(&bytes[..n])?;
    }
    let after = input.metadata()?;
    ensure!(before.len() == after.len() && before.modified()? == after.modified()?, "数据源文件在同步时发生变化");
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        let path_meta = fs::symlink_metadata(path)?;
        ensure!(path_meta.is_file() && path_meta.dev() == after.dev() && path_meta.ino() == after.ino(), "数据源文件在同步时发生变化");
    }
    staged.as_file_mut().sync_all()?;
    Ok((staged,format!("{:x}",hash.finalize())))
}

fn publish(http: &Http, id: &str, version: i64, cancel: &CancellationToken) -> Result<()> {
    // Another authorized publication may temporarily hold a file intent or
    // advance the tenant ACL version. Retry the idempotent publication only
    // after reauthorizing the job; do not bypass the recovery/ACL checks.
    for attempt in 0..200 {
        ensure!(!cancel.is_cancelled(), "同步已取消");
        match publish_once(http, id, version, cancel) {
            Err(error) if attempt < 199 && (scope_changed(&error)
                || error.downcast_ref::<control::Rejected>()
                    .is_some_and(|rejected| rejected.1 == "file_recovery_required")) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
    Err(control::stale())
}

fn publish_once(http: &Http, id: &str, version: i64, cancel: &CancellationToken) -> Result<()> {
    let (scope, destination) = authorize_job(http, id, version)?;
    let service = http.library.service(&http.control, &scope)?;
    let (source, _) = online_import::source(&service.store, id)?;
    let stage = stage_path(&service, &source)?;
    if !stage.exists() { return Ok(()); }
    let root_name = stage.file_name().and_then(|s| s.to_str()).context("数据源目录名称无效")?;
    let mut folders = HashMap::<String,String>::new();
    for entry in WalkDir::new(&stage).min_depth(1).follow_links(false).sort_by_file_name() {
        ensure!(!cancel.is_cancelled(), "同步已取消");
        let entry = entry?;
        ensure!(!entry.file_type().is_symlink(), "数据源暂存目录包含符号链接");
        let relative = entry.path().strip_prefix(&stage)?.to_str().context("数据源包含无法识别的文件名")?;
        for part in Path::new(relative).components() {
            let std::path::Component::Normal(name) = part else { anyhow::bail!("数据源路径无效"); };
            safe_name(name.to_str().context("数据源包含无法识别的文件名")?)?;
        }
        if !folders.contains_key("") {
            let root = folder_for(http, id, version, &destination, root_name, "")?;
            folders.insert(String::new(), root);
        }
        let parent_rel = Path::new(relative).parent().and_then(|p| p.to_str()).unwrap_or("");
        let parent = folders.get(parent_rel).context("数据源目录登记不完整")?.clone();
        if entry.file_type().is_dir() {
            let name = entry.file_name().to_str().context("数据源目录名称无效")?;
            let folder = folder_for(http, id, version, &parent, name, relative)?;
            folders.insert(relative.into(), folder);
            continue;
        }
        ensure!(entry.file_type().is_file() && entry.path().canonicalize()?.starts_with(&stage), "数据源包含不可读取的文件");
        let name = entry.file_name().to_str().context("数据源文件名称无效")?;
        let (first,sha) = stage_file(http,id,version,&parent,entry.path(),cancel)?;
        let previous: Option<(String,i64,String)> = service.store.connection().query_row(
            "SELECT file_id,revision,sha256 FROM enterprise_online_files WHERE source=? AND relative=?",
            params![id,relative], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        if previous.as_ref().is_some_and(|p| p.2 == sha) { continue; }
        let previous_id = previous.as_ref().map(|p| p.0.as_str()).unwrap_or("");
        let previous_revision = previous.as_ref().map_or(0, |p| p.1).to_string();
        let operation = operation_id(&["online-file",id,relative,&sha,previous_id,&previous_revision]);
        let mut staged = Some(first);
        let mut uploaded = None;
        for _ in 0..8 {
            let (scope, _) = authorize_job(http, id, version)?;
            let input = Upload {folder_id:parent.clone(),name:name.into(),operation_id:operation,
                replace:previous.as_ref().map(|(file_id,revision,_)| Replacement {file_id:file_id.clone(),revision:*revision})};
            match http.library.upload(&http.control, &scope, input, staged.take().unwrap(), &format!("online:{id}")) {
                Ok(file) => {uploaded=Some(file);break;}
                Err(error) if scope_changed(&error) => {
                    http.metrics.retry(&scope.tenant_id);
                    let (next,actual) = stage_file(http,id,version,&parent,entry.path(),cancel)?;
                    ensure!(actual == sha, "数据源文件在同步时发生变化");
                    staged=Some(next);
                }
                Err(error) => return Err(error),
            }
        }
        let uploaded = uploaded.ok_or_else(control::stale)?;
        service.store.connection().execute("INSERT INTO enterprise_online_files(source,relative,file_id,revision,sha256)
            VALUES(?,?,?,?,?) ON CONFLICT(source,relative) DO UPDATE SET file_id=excluded.file_id,
            revision=excluded.revision,sha256=excluded.sha256", params![id,relative,uploaded.id,uploaded.revision,sha])?;
    }
    Ok(())
}

fn start(http: &Arc<Http>, id: &str, retry: bool, pending: bool) -> Result<bool> {
    let scope = http.control.online_scope(id)?;
    let version = scope.session.scope_version;
    authorize_job(http, id, version)?;
    let service = http.library.service(&http.control, &scope)?;
    require_available(online_import::source(&service.store, id)?.0.connection.platform)?;
    let target = http.clone();
    let publisher: online_import::Publisher = Arc::new(move |source, cancel| {
        let target = target.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || publish(&target, &source, version, &cancel)).await?
        })
    });
    let started = online_import::start_enterprise(&service, id, retry, pending, publisher)?;
    if started && retry { http.metrics.retry(&scope.tenant_id); }
    if started {
        let http = http.clone();
        let id = id.to_owned();
        tokio::spawn(async move {
            while service.online_import.running(&id) {
                if authorize_job(&http, &id, version).is_err() {
                    // ACL revisions may change while this same job publishes a
                    // file. Re-read once before treating that as revocation.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if authorize_job(&http, &id, version).is_err() {
                        service.online_import.cancel(&id);
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
    }
    Ok(started)
}

pub(super) async fn schedule(http: Arc<Http>, stop: CancellationToken) {
    let mut timer = tokio::time::interval(Duration::from_secs(15));
    loop {
        tokio::select! { _ = stop.cancelled() => break, _ = timer.tick() => {} }
        let jobs = http.control.read(|db| {
            let mut query = db.prepare("SELECT j.id FROM enterprise_online_jobs j WHERE j.state='active'
                AND NOT EXISTS(SELECT 1 FROM enterprise_artifact_jobs a WHERE a.job_id=j.id)")?;
            let rows = query.query_map([], |r| r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        });
        for id in jobs.unwrap_or_default() {
            let due = (|| -> Result<bool> {
                let scope = http.control.online_scope(&id)?;
                let service = http.library.service(&http.control, &scope)?;
                let (_, next) = online_import::source(&service.store, &id)?;
                Ok(next.is_some_and(|when| when <= control::now()))
            })().unwrap_or(false);
            if due { let _ = start(&http, &id, false, true); }
        }
    }
}

pub(super) async fn operation(http: &Arc<Http>, caller: &Scope, action: Action, request: &str,
    disconnected: &CancellationToken) -> Result<Value> {
    let service = http.library.service(&http.control, caller)?;
    match action {
        Action::AccountLogin { platform, .. } => {
            require_available(platform.unwrap_or(Platform::Feishu))?;
            Err(control::Rejected(400,"unsupported","此数据源授权方式尚未接入企业知识库").into())
        }
        Action::List { platform } => {
            let mut result = online_import::handle(&service, Action::List {platform}).await?;
            let rows = result["sources"].as_array_mut().context("数据源格式无效")?;
            let mut allowed = Vec::new();
            for mut row in rows.drain(..) {
                let id = row["source"]["id"].as_str().unwrap_or_default().to_owned();
                if let Ok((folder, active)) = binding(http, caller, &id) {
                    project_source(&mut row["source"], &folder, &service)?;
                    let usable = http.control.online_scope(&id).and_then(|scope| {
                        authorize_job(http, &id, scope.session.scope_version).map(|_| ())
                    }).is_ok();
                    row["_enterprise_disabled"] = json!(!active || !usable);
                    if !active {
                        row["_resume"]=http.control.read_scoped(caller,|db,s|Ok(json!(control::jobs::ticket(db,s,&id)?)))?;
                    }
                    allowed.push(row);
                }
            }
            *rows = allowed;
            result["documents"] = Value::Null;
            Ok(result)
        }
        Action::Save {mut source, secret, auth_session} => {
            require_available(source.connection.platform)?;
            ensure!(source.connection.platform != Platform::Apify && !source.connection.user_access && auth_session.is_none(),
                "请使用网页支持的数据源授权方式");
            let folder = source.directory.clone();
            http.library.writable_folder(&http.control, caller, &folder)?;
            let existing = !source.id.is_empty();
            if existing {
                let (original, _) = binding(http, caller, &source.id)?;
                ensure!(folder == original, "已保存连接不能更改保存位置");
                source.directory = online_import::source(&service.store, &source.id)?.0.directory;
                stage_path(&service, &source)?;
            } else {
                source.directory = staging_root(&service)?.to_string_lossy().into_owned();
            }
            let mut saved = online_import::save_enterprise(&service, source, secret, Box::new(|source, token, next| {
                commit_source(http, caller, &service, &folder, request, source, token, next)
            })).await?;
            project_source(&mut saved, &folder, &service)?;
            Ok(saved)
        }
        Action::Run {id,retry} => { binding(http, caller, &id)?; Ok(json!(start(http,&id,retry,false)?)) }
        Action::Cancel {id} => {
            binding(http, caller, &id)?;
            online_import::handle(&service, Action::Cancel {id}).await
        }
        Action::Remove {id} => {
            binding(http, caller, &id)?;
            let source = online_import::source(&service.store, &id)?.0;
            let stage = stage_path(&service, &source)?;
            if source.connection.platform == Platform::Apify {
                online_import::remove_apify_enterprise(&service, &id, || remove_source(http,caller,&service,&id,request)).await?;
            } else {
                online_import::remove_enterprise(&service, &id, || remove_source(http,caller,&service,&id,request)).await?;
            }
            if stage.exists() { fs::remove_dir_all(stage)?; }
            Ok(Value::Null)
        }
        Action::History {id} => {
            binding(http, caller, &id)?;
            online_import::handle(&service, Action::History {id}).await
        }
        Action::Browse {ref id, ref connection,..} => {
            require_available(connection.platform)?;
            if let Some(id) = id { binding(http, caller, id)?; }
            let cancel = CancellationToken::new();
            guarded(http, caller, disconnected, &cancel, online_import::handle(&service, action)).await
        }
        Action::ApiSample {ref id, ref request, ..} => {
            if let Some(id) = id { binding(http, caller, id)?; }
            if request.allow_lan { check_lan(http, caller)?; }
            let cancel = CancellationToken::new();
            guarded(http, caller, disconnected, &cancel, online_import::handle(&service, action)).await
        }
        Action::ApiPreview {..} => {
            let cancel = CancellationToken::new();
            guarded(http, caller, disconnected, &cancel, online_import::handle(&service, action)).await
        }
        Action::Apify {token, connection, request:mut action} => {
            if let ApifyAction::SaveConnection {directory, ..} = &mut action {
                let folder = if let Some(id) = connection.as_deref() {
                    binding(http, caller, id)?.0
                } else {
                    directory.clone()
                };
                http.library.writable_folder(&http.control, caller, &folder)?;
                *directory = staging_root(&service)?.to_string_lossy().into_owned();
                let mut saved = online_import::apify_enterprise(&service, &token, connection.as_deref(), action,
                    Some(Box::new(|source, secret, next| commit_source(http,caller,&service,&folder,request,source,secret,next)))).await?;
                project_source(&mut saved, &folder, &service)?;
                return Ok(saved);
            }
            if matches!(action, ApifyAction::RemoveConnection) {
                let id = connection.as_deref().ok_or_else(control::invalid)?;
                binding(http, caller, id)?;
                let source = online_import::source(&service.store, id)?.0;
                ensure!(source.connection.platform == Platform::Apify, "连接类型不匹配");
                let stage = stage_path(&service, &source)?;
                online_import::remove_apify_enterprise(&service, id, || remove_source(http,caller,&service,id,request)).await?;
                if stage.exists() { fs::remove_dir_all(stage)?; }
                return Ok(Value::Null);
            }
            if matches!(action, ApifyAction::Import {..}) {
                let id = connection.as_deref().ok_or_else(control::invalid)?;
                let (folder, _) = binding(http, caller, id)?;
                let job = http.control.online_scope(id)?;
                let version = job.session.scope_version;
                authorize_job(http, id, version)?;
                let cancel = CancellationToken::new();
                let mut result = guarded(http, caller, disconnected, &cancel,
                    online_import::apify_enterprise(&service, &token, Some(id), action,
                        Some(Box::new(|source, secret, _| {
                            let (job, _) = authorize_job(http, id, version)?;
                            http.control.write_scoped(caller, |db, scope| {
                                ensure!(scope.acl_version == job.acl_version, "数据源权限已变化");
                                let valid: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM enterprise_online_jobs
                                    WHERE id=? AND tenant_id=? AND scope_version=? AND state='active')",
                                    params![id,scope.tenant_id,version], |r| r.get(0))?;
                                ensure!(valid, "数据源授权已停止");
                                crate::models::save_online_secret(&service.data_dir, &source.id, secret)
                            })
                        })))).await?;
                let server = http.clone();
                let identity = id.to_owned();
                let publication_cancel = disconnected.child_token();
                tokio::task::spawn_blocking(move || publish(&server,&identity,version,&publication_cancel)).await??;
                let (source, _) = online_import::source(&service.store,id)?;
                let mut projected = serde_json::to_value(source)?;
                project_source(&mut projected, &folder, &service)?;
                result["directory"] = projected["directory"].clone();
                result["_enterprise_source_name"] = projected["_enterprise_source_name"].clone();
                return Ok(result);
            }
            if let Some(id) = connection.as_deref() {
                binding(http, caller, id)?;
                if !matches!(action, ApifyAction::GetConnection | ApifyAction::Describe {..}) {
                    let job = http.control.online_scope(id)?;
                    authorize_job(http,id,job.session.scope_version)?;
                }
            } else if !matches!(action, ApifyAction::Store {..} | ApifyAction::Describe {..}) {
                return Err(control::invalid());
            }
            let cancel = CancellationToken::new();
            guarded(http,caller,disconnected,&cancel,
                online_import::apify_enterprise(&service,&token,connection.as_deref(),action,None)).await
        }
        _ => Err(control::Rejected(400,"unsupported","此数据源授权方式尚未接入企业知识库").into()),
    }
}
