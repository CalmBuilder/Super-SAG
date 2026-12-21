//! Scope the original Agent-deliverable scanner to registered tenant files.
use super::{control, guarded, CancellationToken, Http, Scope};
use crate::{agent_artifacts::{self, EnterpriseAccess, EnterpriseJob}, enterprise::library::{self, FolderCreation, ManagedFile, Replacement, SearchAccess, Upload}, service::Service};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, OptionalExtension};
use sag_protocol::agent_artifacts::{Action, Agent, Options, DEFAULT_FORMATS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::{Duration, Instant}};
use walkdir::WalkDir;

#[derive(Clone)]
pub(super) struct Ticket {
    session: String,
    tenant: String,
    member: String,
    version: i64,
    acl: i64,
    agent: Agent,
    source: String,
    destination: String,
    source_path: PathBuf,
    files: HashMap<String, ManagedFile>,
    folders: HashMap<String, String>,
    formats: Vec<sag_protocol::agent_artifacts::Format>,
    created: Instant,
}

fn job_key(member: &str, agent: Agent) -> String {
    format!("{member}:{}",agent.folder())
}

fn job_id(snapshot: &Ticket) -> String {
    super::online::operation_id(&["artifact-job",&snapshot.tenant,&snapshot.member,
        snapshot.agent.folder(),&snapshot.source,&snapshot.destination]).to_string()
}

fn ticket(http: &Http, caller: &Scope, token: &str) -> Result<Ticket> {
    http.control.read_scoped(caller, |_, _| Ok(()))?;
    let tickets = http.artifact_tickets.lock().map_err(|_| control::stale())?;
    let value = tickets.get(token).filter(|ticket| ticket.created.elapsed() < Duration::from_secs(900))
        .cloned().ok_or_else(control::stale)?;
    if value.session != caller.session.digest || value.tenant != caller.tenant_id
        || value.member != caller.member_id || value.version != caller.session.scope_version
        || value.acl != caller.acl_version { return Err(control::stale()); }
    Ok(value)
}

fn folder_path(access: &SearchAccess, folder: &str) -> Result<PathBuf> {
    access.folders.iter().find_map(|(path,id)| (id == folder).then(|| PathBuf::from(path)))
        .ok_or_else(control::missing)
}

fn project(value: &mut Value, ticket: &Ticket) -> Result<()> {
    if let Some(rows) = value.get_mut("candidates").and_then(Value::as_array_mut) {
        for row in rows {
            let path = row["path"].as_str().context("产物路径无效")?;
            let id = ticket.files.get(path).map(|file| &file.id)
                .or_else(|| ticket.folders.get(path)).ok_or_else(control::stale)?.clone();
            row["path"] = json!(id);
        }
    }
    if let Some(errors) = value.pointer_mut("/report/errors").and_then(Value::as_array_mut) {
        let root = ticket.source_path.to_string_lossy();
        for error in errors {
            if let Some(text) = error.as_str() {
                *error = json!(text.replace(root.as_ref(), "资料目录"));
            }
        }
    }
    Ok(())
}

type StoredJob = (String,String,String,String,bool,String,bool);

fn job(http: &Http, caller: &Scope, agent: Agent) -> Result<Option<StoredJob>> {
    http.control.read_scoped(caller, |db, scope| {
        db.query_row("SELECT a.job_id,a.source_folder_id,j.folder_id,a.formats,a.auto_sync,a.report,j.state='active'
            FROM enterprise_artifact_jobs a JOIN enterprise_online_jobs j ON j.id=a.job_id
            WHERE a.tenant_id=? AND a.member_id=? AND a.agent=?",
            params![scope.tenant_id,scope.member_id,agent.folder()],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)))
            .optional().map_err(Into::into)
    })
}

fn status(http: &Http, caller: &Scope, service: &Service, agent: Agent) -> Result<Value> {
    let (_, access) = http.library.search_access(&http.control, caller)?;
    let saved = job(http,caller,agent)?;
    let resume=match &saved {
        Some(row) if !row.6 => http.control.read_scoped(caller,|db,s|control::jobs::ticket(db,s,&row.0))?,
        _=>None
    };
    let suspended = saved.as_ref().is_some_and(|job| !job.6);
    let auto_requested = saved.as_ref().is_some_and(|job|job.4);
    let (source,destination,formats,running,report) = if let Some((id,source,destination,formats,auto,report,active)) = saved {
        let source_visible = folder_path(&access,&source).is_ok();
        let destination_writable = http.library.writable_folder(&http.control,caller,&destination).is_ok();
        let authorized = active && http.control.online_scope(&id).is_ok() && source_visible && destination_writable;
        (source_visible.then_some(source), if destination_writable {destination} else {String::new()},
            serde_json::from_str::<Value>(&formats)?, auto && authorized, serde_json::from_str::<Value>(&report)?)
    } else {
        (None,String::new(),serde_json::to_value(DEFAULT_FORMATS)?,false,json!({"changed":0,"failed":0,"errors":[]}))
    };
    http.control.read_scoped(caller, |_,_|Ok(()))?;
    let _ = service;
    Ok(json!({"running":running,"_resume":resume,"_enterprise_disabled":suspended || (auto_requested && !running),"options":{"sources":[{"agent":agent,"enabled":true,"directory":source}],
        "formats":formats,"destination":destination},"detected":[{"agent":agent,"directories":[]}],
        "default_destination":"","report":report}))
}

fn path_id(path: &Path) -> Result<String> {
    let value = path.to_str().ok_or_else(control::invalid)?;
    uuid::Uuid::parse_str(value).map_err(|_| control::invalid())?;
    Ok(value.into())
}

fn prepare_scan(http: &Http, caller: &Scope, mut options: Options)
    -> Result<(Arc<Service>,Options,EnterpriseAccess,Ticket)> {
    let [source] = options.sources.as_mut_slice() else { return Err(control::invalid()); };
    let agent = source.agent;
    let source_id = path_id(source.directory.as_ref().ok_or_else(control::invalid)?)?;
    let destination_id = path_id(&options.destination)?;
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let source_path = folder_path(&access,&source_id)?;
    let destination_path = http.library.writable_folder(&http.control,caller,&destination_id)?;
    source.directory = Some(source_path.clone());
    options.destination = destination_path;
    let namespace = format!("{}:{}:{}:{}",caller.member_id,agent.folder(),source_id,destination_id);
    let allowed = EnterpriseAccess {
        folders:access.folders.keys().map(PathBuf::from).filter(|p| p.starts_with(&source_path)).collect(),
        files:access.files.keys().map(PathBuf::from).filter(|p| p.starts_with(&source_path)).collect(),
        namespace,
    };
    let snapshot = Ticket {session:caller.session.digest.clone(),tenant:caller.tenant_id.clone(),
        member:caller.member_id.clone(),version:caller.session.scope_version,acl:caller.acl_version,
        agent,source:source_id,destination:destination_id,source_path,files:access.files,folders:access.folders,
        formats:options.formats.clone(),created:Instant::now()};
    Ok((service,options,allowed,snapshot))
}

fn save_job(http: &Http, caller: &Scope, snapshot: &Ticket, auto: bool, request: &str) -> Result<(String,i64)> {
    let formats = serde_json::to_string(&snapshot.formats)?;
    http.control.write_scoped(caller, |db, scope| {
        if scope.acl_version != snapshot.acl { return Err(control::stale()); }
        let existing: Option<(String,String,String)> = db.query_row(
            "SELECT a.job_id,a.source_folder_id,j.folder_id FROM enterprise_artifact_jobs a
             JOIN enterprise_online_jobs j ON j.id=a.job_id WHERE a.tenant_id=? AND a.member_id=? AND a.agent=?",
            params![scope.tenant_id,scope.member_id,snapshot.agent.folder()],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let id = if let Some((id,source,destination)) = existing {
            if !db.query_row("SELECT state='active' FROM enterprise_online_jobs WHERE id=?", [&id], |r|r.get::<_,bool>(0))? {return Err(control::denied());}
            if source == snapshot.source && destination == snapshot.destination {
                db.execute("UPDATE enterprise_online_jobs SET state='active',scope_version=scope_version+1 WHERE id=?", [&id])?;
                id
            } else {
                db.execute("DELETE FROM enterprise_online_jobs WHERE id=?", [&id])?;
                let id = job_id(snapshot);
                db.execute("INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state)
                    VALUES(?,?,?,?,?,'active')", params![id,scope.tenant_id,scope.member_id,scope.session.user_id,snapshot.destination])?;
                id
            }
        } else {
            let id = job_id(snapshot);
            db.execute("INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state)
                VALUES(?,?,?,?,?,'active')", params![id,scope.tenant_id,scope.member_id,scope.session.user_id,snapshot.destination])?;
            id
        };
        db.execute("INSERT INTO enterprise_artifact_jobs(job_id,tenant_id,member_id,agent,source_folder_id,formats,auto_sync)
            VALUES(?,?,?,?,?,?,?) ON CONFLICT(job_id) DO UPDATE SET formats=excluded.formats,auto_sync=excluded.auto_sync",
            params![id,scope.tenant_id,scope.member_id,snapshot.agent.folder(),snapshot.source,formats,auto])?;
        let version = db.query_row("SELECT scope_version FROM enterprise_online_jobs WHERE id=?", [&id], |r|r.get(0))?;
        control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"artifact_source_saved",&id)?;
        Ok((id,version))
    })
}

/// Resolve both ends of a job on every publication. The returned scope carries
/// the ACL revision checked again by managed folder/file operations.
fn authorized(http: &Http, id: &str, version: i64, expected: Option<&ManagedFile>,
    required_folders: &[(String,String)]) -> Result<(Scope,String,Arc<Service>)> {
    for _ in 0..8 {
        let result: Result<(Scope,String,Arc<Service>)> = (|| {
            let scope = http.control.online_scope(id)?;
            ensure!(scope.session.scope_version == version, "产物任务授权已变化，请重新扫描");
            let (source,destination): (String,String) = http.control.read_scoped(&scope, |db, active| {
                db.query_row("SELECT a.source_folder_id,j.folder_id FROM enterprise_artifact_jobs a
                    JOIN enterprise_online_jobs j ON j.id=a.job_id WHERE a.job_id=? AND a.tenant_id=? AND a.member_id=?",
                    params![id,active.tenant_id,active.member_id], |r| Ok((r.get(0)?,r.get(1)?)))
                    .optional()?.ok_or_else(control::missing)
            })?;
            let (service, access) = http.library.search_access(&http.control,&scope)?;
            folder_path(&access,&source)?;
            http.library.writable_folder(&http.control,&scope,&destination)?;
            for (path,folder_id) in required_folders {
                ensure!(access.folders.get(path) == Some(folder_id), "产物来源目录权限已变化");
            }
            if let Some(expected) = expected {
                let path = expected.path.to_str().context("产物来源路径无效")?;
                let current = access.files.get(path).ok_or_else(control::missing)?;
                ensure!(current.id == expected.id && current.revision == expected.revision && current.sha256 == expected.sha256,
                    "产物来源已更新，请重新扫描");
                ensure!(library::checksum(&current.path)? == current.sha256, "产物来源已更新，请重新扫描");
            }
            http.control.read_scoped(&scope,|_,_|Ok(()))?;
            Ok((scope,destination,service))
        })();
        match result {
            Err(error) if super::online::scope_changed(&error) => continue,
            value => return value,
        }
    }
    Err(control::stale())
}

fn source_folders(snapshot: &Ticket, source: &Path) -> Vec<(String,String)> {
    snapshot.folders.iter().filter(|(path,_)| {
        let path = Path::new(path);
        path.starts_with(&snapshot.source_path) && source.starts_with(path)
    }).map(|(path,id)| (path.clone(),id.clone())).collect()
}

fn target_folder(http: &Http, job: &str, version: i64, parent: &str, name: &str,
    relative: &str, folders: &[(String,String)], reuse: bool) -> Result<String> {
    super::online::safe_name(name)?;
    for _ in 0..8 {
        let (scope,_,_) = authorized(http,job,version,None,folders)?;
        let existing = http.library.folders(&http.control,&scope)?;
        if reuse {
          if let Some(folder) = existing.into_iter().find(|folder| folder.parent_id.as_deref() == Some(parent) && folder.name == name) {
            if folder.level < 2 { return Err(control::denied()); }
            return Ok(folder.id);
          }
        }
        let input = FolderCreation {operation_id:super::online::operation_id(&["artifact-folder",job,relative]),
            parent_id:Some(parent.into()),name:name.into(),manager_id:None};
        match http.library.create(&http.control,&scope,input,&format!("artifact:{job}")) {
            Err(error) if super::online::scope_changed(&error) => continue,
            result => return result,
        }
    }
    Err(control::stale())
}

fn alternative(name: &str, index: usize) -> String {
    if index == 0 { return name.into(); }
    let suffix = index + 1;
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s|s.to_str()).unwrap_or(name);
    match path.extension().and_then(|s|s.to_str()) {
        Some(ext) => format!("{stem} ({suffix}).{ext}"),
        None => format!("{name} ({suffix})"),
    }
}

fn private_directory(stage: &Path, relative: &Path) -> Result<PathBuf> {
    let mut path = stage.to_path_buf();
    match fs::create_dir(&path) {
        Ok(()) => {},
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
        Err(error) => return Err(error.into()),
    }
    ensure!(fs::symlink_metadata(&path)?.is_dir() && path.canonicalize()? == path, "产物暂存目录不可用");
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {anyhow::bail!("产物路径无效");};
        super::online::safe_name(name.to_str().context("产物路径无效")?)?;
        path.push(name);
        match fs::create_dir(&path) {
            Ok(()) => {},
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
            Err(error) => return Err(error.into()),
        }
        ensure!(fs::symlink_metadata(&path)?.is_dir() && path.canonicalize()? == path, "产物暂存目录不可用");
    }
    Ok(path)
}

type Published = (String,String,i64,String);

fn published(service: &Service, job: &str) -> Result<Vec<Published>> {
    let db=service.store.connection();
    let mut query=db.prepare("SELECT relative,file_id,revision,sha256 FROM enterprise_artifact_files WHERE job_id=?")?;
    let rows=query.query_map([job],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

// Mirror only the existence of destination edits into the private cache. The
// original collector then keeps its normal rule: changed archives get a new
// filename or a new complete HTML bundle instead of overwriting user edits.
fn mirror_destination(http: &Http, job: &str, version: i64, stage: &Path,
    item: &agent_artifacts::Candidate, snapshot: &Ticket) -> Result<()> {
    let required=source_folders(snapshot,&item.path);
    let (scope,destination,service)=authorized(http,job,version,None,&required)?;
    let mapped=published(&service,job)?;
    let prior=agent_artifacts::previous_path_enterprise(&service,item)?;
    let parent_relative=PathBuf::from(item.agent.folder()).join(item.relative.parent().unwrap_or_else(||Path::new("")));
    let stage_parent=private_directory(stage,&parent_relative)?;
    let all_folders=http.library.folders(&http.control,&scope)?;
    let mut target=destination;
    let mut exists=true;
    for component in parent_relative.components() {
        let std::path::Component::Normal(name)=component else {anyhow::bail!("产物路径无效");};
        let name=name.to_str().context("产物名称无效")?;
        if let Some(folder)=all_folders.iter().find(|folder|folder.parent_id.as_deref()==Some(&target)&&folder.name==name) {
            if folder.level<2 {return Err(control::denied());}
            target=folder.id.clone();
        } else {exists=false;break;}
    }
    if exists {
        let physical=http.library.writable_folder(&http.control,&scope,&target)?;
        let base=item.relative.file_name().and_then(|name|name.to_str()).context("产物名称无效")?;
        for index in 0..100 {
            let name=if item.bundle && index>0 {format!("{base} ({})",index+1)} else {alternative(base,index)};
            let relative=parent_relative.join(&name);
            let tracked=mapped.iter().any(|entry|Path::new(&entry.0).starts_with(&relative));
            let occupied=physical.join(&name).symlink_metadata().is_ok()
                || all_folders.iter().any(|folder|folder.parent_id.as_deref()==Some(&target)&&folder.name==name);
            let placeholder=stage_parent.join(&name);
            if occupied && !tracked && !placeholder.exists() {
                if item.bundle {fs::create_dir(&placeholder)?;} else {fs::write(&placeholder,[])?;}
            }
            if !occupied && !tracked {break;}
        }
    }
    let Some(prior)=prior.filter(|path|path.starts_with(stage)) else {return Ok(());};
    let relative=prior.strip_prefix(stage)?.to_str().context("产物暂存路径无效")?;
    let related=mapped.iter().filter(|row|if item.bundle {Path::new(&row.0).starts_with(relative)} else {row.0==relative})
        .collect::<Vec<_>>();
    let (_,access)=http.library.search_access(&http.control,&scope)?;
    let mut edited=!prior.exists() || related.is_empty();
    let mut known=HashSet::<PathBuf>::new();
    let mut bundle_root=None;
    for (relative,file_id,revision,sha) in related {
        let Some(file)=access.files.values().find(|file|&file.id==file_id) else {edited=true;continue;};
        if file.revision!=*revision || file.sha256!=*sha || library::checksum(&file.path).ok().as_deref()!=Some(sha.as_str()) {
            edited=true;
        }
        if item.bundle {
            let suffix=Path::new(relative).strip_prefix(prior.strip_prefix(stage)?)?;
            let mut root=file.path.clone();
            for _ in suffix.components() {root=root.parent().context("产物归档路径无效")?.to_path_buf();}
            if bundle_root.as_ref().is_some_and(|previous|previous!=&root) {edited=true;}
            bundle_root=Some(root);
        }
        known.insert(file.path.clone());
    }
    if item.bundle {
        if let Some(root)=bundle_root {
            for entry in WalkDir::new(root).follow_links(false).into_iter().filter_entry(agent_artifacts::delivery_entry) {
                let entry=entry?;
                if entry.file_type().is_file() && !known.contains(entry.path()) {edited=true;break;}
            }
        } else {edited=true;}
    }
    http.control.read_scoped(&scope,|_,_|Ok(()))?;
    if edited {
        if item.bundle {
            private_directory(stage,prior.strip_prefix(stage)?)?;
            fs::write(prior.join("sag-user-edit-marker"),[])?;
        } else {
            if let Some(parent)=prior.parent() {private_directory(stage,parent.strip_prefix(stage)?)?;}
            fs::write(prior,b"sag-user-edit-marker")?;
        }
    }
    Ok(())
}

fn publish_file(http: &Http, job: &str, version: i64, relative: &str, mapping: &str, path: &Path,
    target: &str, expected: &ManagedFile, folders: &[(String,String)], cancel: &CancellationToken,
    allow_alternative: bool) -> Result<bool> {
    let (_,_,service) = authorized(http,job,version,Some(expected),folders)?;
    let previous: Option<(String,i64,String,String)> = service.store.connection().query_row(
        "SELECT a.file_id,a.revision,a.sha256,f.name FROM enterprise_artifact_files a
         JOIN managed_files f ON f.id=a.file_id WHERE a.job_id=? AND a.relative=?",
        params![job,mapping], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
    if previous.as_ref().is_some_and(|item| item.2 == expected.sha256) { return Ok(false); }
    let original = path.file_name().and_then(|value|value.to_str()).context("产物文件名称无效")?;
    super::online::safe_name(original)?;
    let previous_id = previous.as_ref().map(|item|item.0.as_str()).unwrap_or("");
    let previous_version = previous.as_ref().map_or(0,|item|item.1).to_string();
    let mut replace = previous.as_ref().map(|(id,version,_,_)| (id.clone(),*version));
    let mut index = 0usize;
    while index < 100 {
        let name = if index == 0 { previous.as_ref().map(|item|item.3.clone()).unwrap_or_else(||original.into()) }
            else {alternative(original,index)};
        super::online::safe_name(&name)?;
        let operation = super::online::operation_id(&["artifact-file",job,mapping,relative,&expected.sha256,
            previous_id,&previous_version,&index.to_string()]);
        let mut retry = 0;
        loop {
            ensure!(!cancel.is_cancelled(), "产物导入已停止");
            let (scope,_,_) = authorized(http,job,version,Some(expected),folders)?;
            let staged = match http.library.staging(&http.control,&scope,target) {
                Err(error) if super::online::scope_changed(&error) && retry < 8 => {http.metrics.retry(&scope.tenant_id);retry+=1;continue;}
                result => result?,
            };
            let (staged,sha) = super::online::copy_staged(staged,path,cancel)?;
            ensure!(sha == expected.sha256, "产物来源已更新，请重新扫描");
            let (scope,_,_) = authorized(http,job,version,Some(expected),folders)?;
            let input = Upload {folder_id:target.into(),name:name.clone(),operation_id:operation,
                replace:replace.as_ref().map(|(id,revision)| Replacement {file_id:id.clone(),revision:*revision})};
            match http.library.upload(&http.control,&scope,input,staged,&format!("artifact:{job}")) {
                Ok(file) => {
                    service.store.connection().execute("INSERT INTO enterprise_artifact_files(job_id,relative,file_id,revision,sha256)
                        VALUES(?,?,?,?,?) ON CONFLICT(job_id,relative) DO UPDATE SET file_id=excluded.file_id,
                        revision=excluded.revision,sha256=excluded.sha256",params![job,mapping,file.id,file.revision,sha])?;
                    return Ok(true);
                }
                Err(error) if super::online::scope_changed(&error) && retry < 8 => {http.metrics.retry(&scope.tenant_id);retry+=1;continue;}
                Err(error) if error.downcast_ref::<control::Rejected>().is_some_and(|e| e.1 == "conflict" || e.1 == "not_found") => {
                    if !allow_alternative { return Err(error); }
                    replace=None;
                    index+=1;
                    break;
                }
                Err(error) => return Err(error),
            }
        }
    }
    Err(control::conflict())
}

fn publish_artifact(http: &Http, job: &str, version: i64, stage: &Path, output: &Path,
    item: &agent_artifacts::Candidate, snapshot: &Ticket, cancel: &CancellationToken) -> Result<bool> {
    ensure!(output.starts_with(stage) && output.canonicalize()?.starts_with(stage), "产物暂存路径无效");
    let base = if item.bundle { output } else { output.parent().context("产物路径无效")? };
    let mut cache = HashMap::<String,String>::new();
    let mut changed = false;
    let entries = WalkDir::new(output).follow_links(false).sort_by_file_name();
    for entry in entries {
        ensure!(!cancel.is_cancelled(), "产物导入已停止");
        let entry = entry?;
        ensure!(!entry.file_type().is_symlink(), "产物暂存目录包含符号链接");
        let relative = entry.path().strip_prefix(stage)?.to_str().context("产物路径无效")?;
        let original = if item.bundle { item.path.join(entry.path().strip_prefix(base)?) } else { item.path.clone() };
        let folders = source_folders(snapshot,&original);
        let (_,destination,_) = authorized(http,job,version,None,&folders)?;
        let parent_rel = if entry.file_type().is_dir() { Path::new(relative) }
            else { Path::new(relative).parent().unwrap_or_else(||Path::new("")) };
        let mut parent = destination;
        let mut partial = PathBuf::new();
        for component in parent_rel.components() {
            let std::path::Component::Normal(name) = component else { anyhow::bail!("产物路径无效"); };
            let name = name.to_str().context("产物名称无效")?;
            partial.push(name);
            let key = partial.to_str().context("产物路径无效")?.to_owned();
            let folder = if let Some(id) = cache.get(&key) {id.clone()} else {
                let bundle_root = item.bundle && partial == output.strip_prefix(stage)?;
                let id = target_folder(http,job,version,&parent,name,&key,&folders,!bundle_root)?;
                cache.insert(key,id.clone());
                id
            };
            parent=folder;
        }
        if entry.file_type().is_file() {
            let key = original.to_str().context("产物来源路径无效")?;
            let expected = snapshot.files.get(key).ok_or_else(control::missing)?;
            changed |= publish_file(http,job,version,relative,relative,entry.path(),&parent,expected,&folders,cancel,!item.bundle)?;
        } else {
            ensure!(entry.file_type().is_dir(), "产物不是普通文件或文件夹");
        }
    }
    if item.bundle {
        let relative=output.strip_prefix(stage)?;
        let (_,_,service)=authorized(http,job,version,None,&source_folders(snapshot,&item.path))?;
        for (path,file_id,revision,sha) in published(&service,job)? {
            if !Path::new(&path).starts_with(relative) || stage.join(&path).is_file() {continue;}
            let folders=source_folders(snapshot,&item.path);
            let mut removed=false;
            for _ in 0..8 {
                let (scope,_,_)=authorized(http,job,version,None,&folders)?;
                match http.library.delete_unmodified_artifact(&http.control,&scope,&file_id,revision,&sha,cancel,&format!("artifact:{job}")) {
                    Ok(()) => {removed=true;break;}
                    Err(error) if super::online::scope_changed(&error) => continue,
                    Err(error) => return Err(error),
                }
            }
            ensure!(removed,"产物目录权限正在变化，请重试");
            service.store.connection().execute("DELETE FROM enterprise_artifact_files WHERE job_id=? AND relative=?",
                params![job,path])?;
            changed=true;
        }
    }
    Ok(changed)
}

#[derive(Default, Serialize, Deserialize)]
struct Report {changed:usize, failed:usize, errors:Vec<String>}

fn inputs<'a>(snapshot: &'a Ticket, item: &agent_artifacts::Candidate) -> Result<Vec<&'a ManagedFile>> {
    let files = if item.bundle {
        snapshot.files.values().filter(|file| file.path.starts_with(&item.path)).collect::<Vec<_>>()
    } else {
        vec![snapshot.files.get(item.path.to_str().context("产物路径无效")?).ok_or_else(control::missing)?]
    };
    ensure!(!files.is_empty(), "产物来源已变化，请重新扫描");
    Ok(files)
}

fn check_inputs(http: &Http, job: &str, version: i64, snapshot: &Ticket,
    item: &agent_artifacts::Candidate, cancel: &CancellationToken) -> Result<()> {
    for file in inputs(snapshot,item)? {
        ensure!(!cancel.is_cancelled(), "产物导入已停止");
        let folders = source_folders(snapshot,&file.path);
        authorized(http,job,version,Some(file),&folders)?;
    }
    Ok(())
}

#[derive(Clone)]
struct WatchedInput {
    files: Vec<ManagedFile>,
    folders: Vec<(String,String)>,
}

#[derive(Default)]
struct InputWatch {
    epoch: u64,
    current: Option<WatchedInput>,
}

fn watch_item(watch: &Mutex<InputWatch>, snapshot: &Ticket, item: &agent_artifacts::Candidate) -> Result<()> {
    let files = inputs(snapshot,item)?.into_iter().cloned().collect::<Vec<_>>();
    let folders = files.iter().flat_map(|file| source_folders(snapshot,&file.path))
        .collect::<HashSet<_>>().into_iter().collect();
    let mut state = watch.lock().map_err(|_| control::stale())?;
    state.epoch = state.epoch.wrapping_add(1);
    state.current = Some(WatchedInput {files,folders});
    Ok(())
}

fn clear_watch(watch: &Mutex<InputWatch>) {
    if let Ok(mut state) = watch.lock() {
        state.epoch = state.epoch.wrapping_add(1);
        state.current = None;
    }
}

fn update_report(http: &Http, job: &str, version: i64, report: &Report) -> Result<()> {
    let encoded = serde_json::to_string(report)?;
    http.control.write(|db| {
        db.execute("UPDATE enterprise_artifact_jobs SET report=? WHERE job_id=? AND EXISTS
            (SELECT 1 FROM enterprise_online_jobs j WHERE j.id=? AND j.scope_version=?)",
            params![encoded,job,job,version])?;
        Ok(())
    })
}

fn run(http: &Http, job: &str, version: i64, scan: agent_artifacts::Scan, snapshot: &Ticket,
    selected: impl Fn(&agent_artifacts::Candidate)->bool, auto: bool, scheduled: bool,
    cancel: &CancellationToken, watch: &Mutex<InputWatch>) -> Result<Report> {
    let (_,_,service) = authorized(http,job,version,None,&[])?;
    let stage = agent_artifacts::staging_enterprise(&service,job)?;
    let mut initial = scan.page(0);
    project(&mut initial,snapshot)?;
    let mut report: Report = serde_json::from_value(initial["report"].clone())?;
    for item in &scan.candidates {
        if cancel.is_cancelled() { report.failed+=1;report.errors.push("产物导入已停止".into());break; }
        let chosen = selected(item);
        if !chosen && !auto { continue; }
        let result = (|| -> Result<bool> {
            watch_item(watch,snapshot,item)?;
            check_inputs(http,job,version,snapshot,item,cancel)?;
            if !chosen {
                agent_artifacts::exclude_enterprise(&service,item,cancel)?;
                return Ok(false);
            }
            let mut mirrored=false;
            for _ in 0..8 {
                match mirror_destination(http,job,version,&stage,item,snapshot) {
                    Ok(()) => {mirrored=true;break;}
                    Err(error) if super::online::scope_changed(&error) => continue,
                    Err(error) => return Err(error),
                }
            }
            ensure!(mirrored, "产物目录权限正在变化，请重试");
            check_inputs(http,job,version,snapshot,item,cancel)?;
            let prepared = agent_artifacts::prepare_enterprise(&service,item,&stage,cancel)?;
            let output = prepared.path.clone();
            let published = (|| -> Result<bool> {
                check_inputs(http,job,version,snapshot,item,cancel)?;
                match output.as_ref() {
                    Some(path) => publish_artifact(http,job,version,&stage,path,item,snapshot,cancel),
                    None => Ok(false),
                }
            })();
            match published {
                Ok(changed) => {agent_artifacts::commit_enterprise(&service,prepared)?;Ok(changed)}
                Err(error) => {
                    if let Some(path) = output.filter(|path|path.starts_with(&stage)) {
                        if path.is_dir() {let _ = fs::remove_dir_all(path);} else {let _ = fs::remove_file(path);}
                    }
                    Err(error)
                }
            }
        })();
        clear_watch(watch);
        match result {
            Ok(true) => report.changed+=1,
            Ok(false) => {},
            Err(error) => {
                report.failed+=1;
                if report.errors.len()<10 {
                    let name=item.path.file_name().and_then(|name|name.to_str()).unwrap_or("产物");
                    let message=error.to_string().replace(snapshot.source_path.to_string_lossy().as_ref(),"资料目录")
                        .replace(stage.to_string_lossy().as_ref(),"暂存目录");
                    report.errors.push(format!("{name} · {message}"));
                }
            }
        }
    }
    if !scheduled || report.changed > 0 || report.failed > 0 { update_report(http,job,version,&report)?; }
    Ok(report)
}

fn alive(http: &Http, id: &str, version: i64, watch: &Mutex<InputWatch>,
    checked: &mut Option<(u64,i64)>) -> Result<()> {
    for _ in 0..4 {
        let result: Result<()> = (|| {
            let scope = http.control.online_scope(id)?;
            ensure!(scope.session.scope_version == version, "产物授权已变化");
            let (source,destination): (String,String) = http.control.read_scoped(&scope,|db,scope| db.query_row(
                "SELECT a.source_folder_id,j.folder_id FROM enterprise_artifact_jobs a JOIN enterprise_online_jobs j ON j.id=a.job_id
                 WHERE a.job_id=? AND a.tenant_id=? AND a.member_id=?",
                params![id,scope.tenant_id,scope.member_id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or_else(control::missing))?;
            let folders = http.library.folders(&http.control,&scope)?;
            ensure!(folders.iter().any(|folder|folder.id==source&&folder.level>=1), "产物来源无读取权限");
            http.library.writable_folder(&http.control,&scope,&destination)?;
            let (epoch,current) = {
                let state = watch.lock().map_err(|_| control::stale())?;
                (state.epoch,state.current.clone())
            };
            if let Some(current) = current {
                if *checked != Some((epoch,scope.acl_version)) {
                    let (_,access) = http.library.search_access(&http.control,&scope)?;
                    for (path,folder) in current.folders {
                        ensure!(access.folders.get(&path) == Some(&folder), "产物来源目录权限已变化");
                    }
                    for expected in current.files {
                        let path = expected.path.to_str().context("产物来源路径无效")?;
                        let file = access.files.get(path).ok_or_else(control::missing)?;
                        ensure!(file.id == expected.id && file.revision == expected.revision && file.sha256 == expected.sha256,
                            "产物来源已更新，请重新扫描");
                    }
                    http.control.read_scoped(&scope,|_,_|Ok(()))?;
                    *checked = Some((epoch,scope.acl_version));
                }
            } else {
                *checked = None;
            }
            Ok(())
        })();
        match result {
            Err(error) if super::online::scope_changed(&error) => continue,
            value => return value,
        }
    }
    Err(control::stale())
}

async fn run_guarded(http: Arc<Http>, id: String, version: i64, scan: agent_artifacts::Scan,
    snapshot: Ticket, exceptions: HashSet<String>, exclude_all: bool, auto: bool,
    guard: EnterpriseJob, disconnected: CancellationToken) -> Result<Value> {
    let cancel = CancellationToken::new();
    let finish = CancellationToken::new();
    let monitor_http = http.clone();
    let monitor_id = id.clone();
    let monitor_cancel = cancel.clone();
    let monitor_finish = finish.clone();
    let monitor_service = http.library.service(&http.control,&http.control.online_scope(&id)?)?;
    let watch = Arc::new(Mutex::new(InputWatch::default()));
    let monitor_watch = watch.clone();
    tokio::spawn(async move {
        let mut timer=tokio::time::interval(Duration::from_millis(200));
        let mut checked=None;
        loop {
            tokio::select! {
                _=monitor_finish.cancelled()=>break,
                _=monitor_service.stop.cancelled()=>{monitor_cancel.cancel();break;},
                _=disconnected.cancelled()=>{monitor_cancel.cancel();break;},
                _=timer.tick()=>{
                    if alive(&monitor_http,&monitor_id,version,&monitor_watch,&mut checked).is_err() {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        if alive(&monitor_http,&monitor_id,version,&monitor_watch,&mut checked).is_err() {monitor_cancel.cancel();break;}
                    }
                }
            }
        }
    });
    let work_cancel=cancel.clone();
    let result=tokio::task::spawn_blocking(move || {
        let _guard=guard;
        run(&http,&id,version,scan,&snapshot,|item|exclude_all==exceptions.contains(&item.id),auto,false,&work_cancel,&watch)
    }).await;
    finish.cancel();
    Ok(serde_json::to_value(result??)?)
}

async fn scheduled(http: Arc<Http>, id: String, stop: CancellationToken) -> Result<()> {
    let scope = http.control.online_scope(&id)?;
    let version = scope.session.scope_version;
    let (source,destination,formats,agent): (String,String,String,String) = http.control.read_scoped(&scope,|db,scope| {
        db.query_row("SELECT a.source_folder_id,j.folder_id,a.formats,a.agent FROM enterprise_artifact_jobs a
            JOIN enterprise_online_jobs j ON j.id=a.job_id WHERE a.job_id=? AND a.tenant_id=? AND a.member_id=? AND a.auto_sync=1",
            params![id,scope.tenant_id,scope.member_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))
            .optional()?.ok_or_else(control::missing)
    })?;
    let agent: Agent = serde_json::from_value(json!(agent))?;
    let options = Options {sources:vec![sag_protocol::agent_artifacts::Source {
        agent,enabled:true,directory:Some(PathBuf::from(source))}],
        formats:serde_json::from_str(&formats)?,destination:PathBuf::from(destination)};
    let (service,options,allowed,snapshot) = prepare_scan(&http,&scope,options)?;
    let guard = EnterpriseJob::start(service.clone(),job_key(&scope.member_id,agent))?;
    let cancel = stop.child_token();
    let finish = CancellationToken::new();
    let monitor_http=http.clone();
    let monitor_id=id.clone();
    let monitor_cancel=cancel.clone();
    let monitor_finish=finish.clone();
    let monitor_stop=service.stop.clone();
    let watch=Arc::new(Mutex::new(InputWatch::default()));
    let monitor_watch=watch.clone();
    tokio::spawn(async move {
        let mut timer=tokio::time::interval(Duration::from_millis(200));
        let mut checked=None;
        loop {
            tokio::select! {
                _=monitor_finish.cancelled()=>break,
                _=monitor_stop.cancelled()=>{monitor_cancel.cancel();break;},
                _=monitor_cancel.cancelled()=>break,
                _=timer.tick()=>{
                    if alive(&monitor_http,&monitor_id,version,&monitor_watch,&mut checked).is_err() {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        if alive(&monitor_http,&monitor_id,version,&monitor_watch,&mut checked).is_err(){monitor_cancel.cancel();break;}
                    }
                }
            }
        }
    });
    let result=tokio::task::spawn_blocking(move || {
        let _guard=guard;
        agent_artifacts::staging_enterprise(&service,&id)?;
        ensure!(!cancel.is_cancelled(), "产物同步已停止");
        let scan=agent_artifacts::plan_enterprise(&service,options,&allowed,&cancel)?;
        run(&http,&id,version,scan,&snapshot,|_|true,true,true,&cancel,&watch)?;
        Ok::<(),anyhow::Error>(())
    }).await;
    finish.cancel();
    result??;
    Ok(())
}

pub(super) async fn schedule(http: Arc<Http>, stop: CancellationToken) {
    let mut timer=tokio::time::interval(Duration::from_secs(30));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let permits=Arc::new(tokio::sync::Semaphore::new(4));
    loop {
        tokio::select! {_=stop.cancelled()=>break,_=timer.tick()=>{}}
        let jobs=http.control.read(|db| {
            let mut query=db.prepare("SELECT a.job_id FROM enterprise_artifact_jobs a
                JOIN enterprise_online_jobs j ON j.id=a.job_id WHERE a.auto_sync=1 AND j.state='active'")?;
            let rows=query.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        }).unwrap_or_default();
        for id in jobs {
            let Ok(permit)=permits.clone().try_acquire_owned() else {break;};
            let http=http.clone();
            let stop=stop.clone();
            tokio::spawn(async move {let _permit=permit;let _=scheduled(http,id,stop).await;});
        }
    }
}

pub(super) async fn operation(http: &Arc<Http>, caller: &Scope, action: Action, request: &str,
    disconnected: &CancellationToken) -> Result<Value> {
    let service = http.library.service(&http.control, caller)?;
    match action {
        Action::Status {agent} => status(http,caller,&service,agent),
        Action::Scan {options} => {
            let (service,options,allowed,snapshot) = prepare_scan(http,caller,options)?;
            let guard = EnterpriseJob::start(service.clone(),job_key(&caller.member_id,snapshot.agent))?;
            let recovery_id = job_id(&snapshot);
            let cancel = CancellationToken::new();
            let copy = cancel.clone();
            let service = service.clone();
            let work = async move { tokio::task::spawn_blocking(move || {
                let _guard = guard;
                agent_artifacts::staging_enterprise(&service,&recovery_id)?;
                ensure!(!copy.is_cancelled(), "产物扫描已停止");
                agent_artifacts::scan_enterprise(&service,options,&allowed,&copy)
            }).await? };
            let mut result = guarded(http,caller,disconnected,&cancel,work).await?;
            let token = result["scan"].as_str().context("产物扫描标识无效")?.to_owned();
            project(&mut result,&snapshot)?;
            let mut tickets = http.artifact_tickets.lock().map_err(|_| control::stale())?;
            tickets.retain(|_, value| value.created.elapsed() < Duration::from_secs(900));
            ensure!(tickets.len() < 128, "产物扫描任务过多，请稍后重试");
            tickets.insert(token,snapshot);
            Ok(result)
        }
        Action::Page {scan,page} => {
            let snapshot = ticket(http,caller,&scan)?;
            let _access = service.agent_artifacts.access()?;
            let mut result = agent_artifacts::page_enterprise(&service,&scan,page)?;
            project(&mut result,&snapshot)?;
            http.control.read_scoped(caller, |_,_|Ok(()))?;
            Ok(result)
        }
        Action::Start {scan,exclude_all,exceptions,auto_sync} => {
            let snapshot = ticket(http,caller,&scan)?;
            let guard = EnterpriseJob::start(service.clone(),job_key(&caller.member_id,snapshot.agent))?;
            let plan = agent_artifacts::take_enterprise(&service,&scan)?;
            http.artifact_tickets.lock().map_err(|_| control::stale())?.remove(&scan);
            let (id,version) = save_job(http,caller,&snapshot,auto_sync,request)?;
            run_guarded(http.clone(),id,version,plan,snapshot,exceptions.into_iter().collect(),
                exclude_all,auto_sync,guard,disconnected.clone()).await
        }
        Action::Stop {agent} => {
            let (id,_,_,_,_,_,_) = job(http,caller,agent)?.ok_or_else(control::missing)?;
            http.control.write_scoped(caller, |db,scope| {
                db.execute("UPDATE enterprise_artifact_jobs SET auto_sync=0 WHERE job_id=? AND tenant_id=? AND member_id=?",
                    params![id,scope.tenant_id,scope.member_id])?;
                control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"artifact_sync_stopped",&id)
            })?;
            Ok(Value::Null)
        }
    }
}
