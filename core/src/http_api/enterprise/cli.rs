//! Account-scoped access to the existing CLI search engine.
use super::{control, guarded, Arc, CancellationToken, Duration, Http, Scope};
use super::super::{access::KeyScope, search_with_store, SearchExecution, SearchRequest};
use anyhow::{ensure, Result};
use sag_protocol::{AddOutput, Command, Response, SearchMode, SearchOutput, SearchResult, VERSION};
use sag_protocol::types::Root;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::time::Instant;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    path: PathBuf,
    command: Command,
    #[serde(default = "default_timeout")]
    timeout: u64,
}

fn default_timeout() -> u64 { sag_protocol::DEFAULT_TIMEOUT }

#[derive(Deserialize)]
struct Hit {
    path: String,
    heading: String,
    start_line: usize,
    end_line: usize,
    content: String,
}

#[derive(Deserialize)]
struct SearchResultValue {
    results: Vec<Hit>,
    truncated: bool,
}

#[derive(Deserialize)]
struct VisibleRoot {
    path: String,
    status: String,
    indexed_files: usize,
}

fn visible_roots(access: &KeyScope, service: &crate::service::Service, names: &HashMap<String, String>) -> Result<Vec<Root>> {
    let visible = access.status_roots(&service.store).map_err(|_| control::denied())?;
    let visible: Vec<VisibleRoot> = serde_json::from_value(json!(visible))?;
    Ok(visible.into_iter().map(|root| Root {
        name: names.get(&root.path).cloned().unwrap_or_default(),
        path: root.path,
        status: root.status,
        count: root.indexed_files,
        error: None,
    }).collect())
}

fn directory(path: &Path) -> Result<String> {
    if !path.is_absolute() { return Err(control::denied()); }
    let path = path.canonicalize().map_err(|_| control::denied())?;
    if !path.is_dir() { return Err(control::denied()); }
    crate::store::path_text(&path)
}

async fn guarded_cli<T>(
    http: &Http, caller: &Scope, disconnected: &CancellationToken, cancel: &CancellationToken,
    access: &KeyScope, work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let operation = guarded(http, caller, disconnected, cancel, work);
    tokio::pin!(operation);
    let mut clock = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            biased;
            _ = clock.tick() => if !access.cli_current() { cancel.cancel(); return Err(control::stale()); },
            result = &mut operation => {
                if !access.cli_current() { cancel.cancel(); return Err(control::stale()); }
                return result;
            }
        }
    }
}

pub(super) async fn execute(
    http: &Arc<Http>,
    caller: &Scope,
    input: Input,
    id: &str,
    disconnected: &CancellationToken,
) -> Result<Value> {
    if matches!(&input.command, Command::Status) {
        let service = http.library.service(&http.control, caller)?;
        let status = http.control.read_scoped(caller, |_, _| service.cli.status())?;
        Ok(json!(Response::Status(status)))
    } else if let Command::Configure { enable, url, model, key, auth_mode } = input.command.clone() {
        let service = http.library.service(&http.control, caller)?;
        let changed = enable || url.is_some() || model.is_some() || key.is_some() || auth_mode.is_some();
        let action = if changed { "cli_configuration_updated" } else { "cli_configuration_viewed" };
        let config = http.library.configure(&http.control, caller, id, action,
            || service.cli.configure_model(enable, url, model, key, auth_mode))?;
        if changed { super::settings::settings_changed(&service, id); }
        Ok(json!(Response::Configured(config)))
    } else if matches!(&input.command, Command::Remove) {
        let requested = input.path.canonicalize().map_err(|_| control::denied())?;
        let path = crate::store::path_text(&requested)?;
        let (service, visible) = http.library.search_access(&http.control, caller)?;
        let folder = visible.folders.contains_key(&path);
        let file = visible.files.get(&path).cloned();
        let version = service.cli.access_version();
        let access = KeyScope::enterprise_cli(http.control.clone(), caller.clone(), visible, service.cli.clone())
            .map_err(|_| control::denied())?;
        if !access.cli_current() || service.cli.access_version() != version { return Err(control::stale()); }
        if requested.is_dir() && folder {
            http.library.cli_folder_action(&http.control, caller, &requested, false, id, version, None, disconnected)?;
            return Ok(json!(Response::Removed { path }));
        }
        let file = file.ok_or_else(control::denied)?;
        http.library.cli_file_action(&http.control, caller, &file.id, Some(file.revision), "remove", id, version)?;
        Ok(json!(Response::Removed { path }))
    } else if matches!(&input.command, Command::Add | Command::AddWithTypes { .. }) {
        if input.path.is_dir() { restore_folder(http, caller, input, id, disconnected).await }
        else { restore_file(http, caller, input, id, disconnected).await }
    } else if matches!(&input.command, Command::List | Command::Check) {
        let (service, visible) = http.library.search_access(&http.control, caller)?;
        let names = visible.names.clone();
        let documents = visible.documents.clone();
        let access = KeyScope::enterprise_cli(http.control.clone(), caller.clone(), visible, service.cli.clone())
            .map_err(|_| control::denied())?;
        let roots = visible_roots(&access, &service, &names)?;
        let response = if matches!(&input.command, Command::Check) {
            let path = directory(&input.path)?;
            access.resolve(&service.store, std::slice::from_ref(&path)).map_err(|_| control::denied())?;
            let mut result = service.cli.check(Path::new(&path)).map_err(|_| control::denied())?;
            result.indexed_files = documents.values().filter(|source| Path::new(source).starts_with(&path)).count();
            result.roots = roots.into_iter().filter(|root| Path::new(&path).starts_with(&root.path)
                || Path::new(&root.path).starts_with(&path)).collect();
            Response::Checked(result)
        } else {
            Response::Roots(roots)
        };
        http.control.read_scoped(caller, |_, _| Ok(()))?;
        if !access.cli_current() { return Err(control::stale()); }
        Ok(json!(response))
    } else if matches!(&input.command, Command::Search { .. }) {
        search(http, caller, input, id, disconnected).await
    } else if matches!(&input.command, Command::Match(_)) {
        match_files(http, caller, input, id, disconnected).await
    } else {
        Err(control::denied())
    }
}

async fn restore_folder(http: &Arc<Http>, caller: &Scope, input: Input, id: &str,
    disconnected: &CancellationToken) -> Result<Value> {
    ensure!((1..=86400).contains(&input.timeout), "等待时间超出允许范围");
    let extensions = if let Command::AddWithTypes { extensions } = &input.command {
        let mut extensions: Vec<_> = extensions.iter()
            .map(|extension| extension.trim().trim_start_matches('.').to_ascii_lowercase()).collect();
        ensure!(!extensions.is_empty(), "请至少指定一种文件扩展名");
        for extension in &extensions {
            let sample = PathBuf::from(format!("file.{extension}"));
            ensure!(crate::text::is_supported(&sample) || crate::anydoc::handles(&sample)
                || crate::text::is_valid_custom_extension(extension),
                "不支持的索引格式：{extension}。--types 支持文本、代码、自定义纯文本扩展名及内置文档格式，如 md,txt,sv,hjson,py,docx,pdf,xlsx");
        }
        extensions.sort();
        extensions.dedup();
        Some(extensions)
    } else { None };
    if input.path.symlink_metadata().map_err(|_| control::denied())?.file_type().is_symlink() {
        return Err(control::denied());
    }
    let requested = input.path.canonicalize().map_err(|_| control::denied())?;
    let path = crate::store::path_text(&requested)?;
    let (service, visible) = http.library.search_access(&http.control, caller)?;
    let version = service.cli.access_version();
    let access = KeyScope::enterprise_cli(http.control.clone(), caller.clone(), visible, service.cli.clone())
        .map_err(|_| control::denied())?;
    if !access.cli_current() || service.cli.access_version() != version { return Err(control::stale()); }
    let registered = http.library.cli_folder_registered(&http.control, caller, &requested)?;
    let require_manage = registered || extensions.is_some();
    let (folder, root) = {
        let http = http.clone();
        let caller = caller.clone();
        let path = requested.clone();
        let request = id.to_owned();
        let disconnected = disconnected.clone();
        tokio::task::spawn_blocking(move || {
            if registered {
                http.library.cli_folder_action(&http.control, &caller, &path, true, &request, version, extensions.as_deref(), &disconnected)
            } else {
                http.library.cli_register_new_folder(&http.control, &caller, &path, &request, version, extensions.as_deref(), &disconnected)
            }
        }).await??
    };
    let after_registration = http.control.scope(&caller.session, &caller.tenant_id, caller.session.scope_version)?;
    if after_registration.member_id != caller.member_id || caller.acl_version.checked_add(1) != Some(after_registration.acl_version) {
        return Err(control::stale());
    }
    if registered {
        let http = http.clone();
        let path = requested.clone();
        let request = id.to_owned();
        let disconnected = disconnected.clone();
        tokio::task::spawn_blocking(move || {
            http.library.cli_reconcile_folder(&http.control, &after_registration, &path, &request, version, &disconnected)
        }).await??;
    }
    crate::indexer::queue_scan(&service.store, &service.scan, root.clone())?;
    let current = http.control.scope(&caller.session, &caller.tenant_id, caller.session.scope_version)?;
    if current.member_id != caller.member_id { return Err(control::stale()); }
    if !registered && caller.acl_version.checked_add(1) != Some(current.acl_version) { return Err(control::stale()); }
    let check_folder = |scope: &Scope| {
        if require_manage { http.library.managed_folder_path(&http.control, scope, &folder) }
        else { http.library.writable_folder(&http.control, scope, &folder) }
    };
    if check_folder(&current).map_err(|_| control::stale())? != requested {
        return Err(control::stale());
    }
    let (_, visible) = http.library.search_access(&http.control, &current)?;
    if visible.folders.get(&path) != Some(&folder) { return Err(control::stale()); }
    let wait = async {
        loop {
            if disconnected.is_cancelled() || service.cli.access_version() != version || !service.cli.access().enabled {
                return Err(control::stale());
            }
            http.control.read_scoped(&current, |_, _| Ok(()))?;
            let status = service.store.roots()?.into_iter().find(|item| item.path == root).ok_or_else(control::stale)?;
            if status.status == "ready" || status.status == "partial" {
                if check_folder(&current).map_err(|_| control::stale())? != requested {
                    return Err(control::stale());
                }
                if disconnected.is_cancelled() || service.cli.access_version() != version || !service.cli.access().enabled {
                    return Err(control::stale());
                }
                return Ok(json!(Response::Added(AddOutput {path:path.clone(),index_status:status.status,cli_authorized:true})));
            }
            if status.status == "error" {
                return Err(super::Rejected(409, "index_failed", "文件夹已恢复，但索引失败，请在网页中查看详情").into());
            }
            tokio::select! {
                _ = disconnected.cancelled() => return Err(control::stale()),
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(input.timeout), wait).await
        .map_err(|_| super::Rejected(408, "index_wait_timeout", "文件夹已恢复，但等待索引超时；索引可能仍在继续"))?
}

async fn restore_file(http: &Arc<Http>, caller: &Scope, input: Input, id: &str,
    disconnected: &CancellationToken) -> Result<Value> {
    ensure!((1..=86400).contains(&input.timeout), "等待时间超出允许范围");
    if input.path.symlink_metadata().map_err(|_| control::denied())?.file_type().is_symlink() {
        return Err(control::denied());
    }
    let requested = input.path.canonicalize().map_err(|_| control::denied())?;
    let path = crate::store::path_text(&requested)?;
    let parent = requested.parent().ok_or_else(control::denied)?;
    let parent = crate::store::path_text(parent)?;
    let (service, visible) = http.library.search_access(&http.control, caller)?;
    let folder = visible.folders.get(&parent).cloned().ok_or_else(control::denied)?;
    let removed = http.library.removed_files(&http.control, caller)?.into_iter()
        .find(|file| file.folder_id == folder && Path::new(&parent).join(&file.name) == requested);
    let version = service.cli.access_version();
    let access = KeyScope::enterprise_cli(http.control.clone(), caller.clone(), visible, service.cli.clone())
        .map_err(|_| control::denied())?;
    if !access.cli_current() || service.cli.access_version() != version { return Err(control::stale()); }
    if matches!(input.command, Command::AddWithTypes { .. }) {
        return Err(super::Rejected(400, "not_supported", "--types 仅适用于文件夹").into());
    }
    let restored = removed.is_some();
    let file = if let Some(file) = removed {
        http.library.cli_file_action(&http.control, caller, &file.id, Some(file.revision), "restore", id, version)?;
        file
    } else {
        let http = http.clone();
        let caller = caller.clone();
        let path = requested.clone();
        let request = id.to_owned();
        let disconnected = disconnected.clone();
        tokio::task::spawn_blocking(move || {
            http.library.cli_add_existing_file(&http.control, &caller, &path, &request, version, &disconnected)
        }).await??
    };
    let root = service.store.roots()?.into_iter().find(|root| requested.starts_with(&root.path))
        .ok_or_else(control::stale)?;
    crate::indexer::queue_scan(&service.store, &service.scan, root.path.clone())?;
    let current = http.control.scope(&caller.session, &caller.tenant_id, caller.session.scope_version)?;
    if current.member_id != caller.member_id { return Err(control::stale()); }
    if http.library.writable_folder(&http.control, &current, &folder).map_err(|_| control::stale())?.as_path() != Path::new(&parent) {
        return Err(control::stale());
    }
    let wait = async {
        loop {
            if disconnected.is_cancelled() || service.cli.access_version() != version || !service.cli.access().enabled {
                return Err(control::stale());
            }
            http.control.read_scoped(&current, |_, _| Ok(()))?;
            let status = service.store.roots()?.into_iter().find(|item| item.path == root.path)
                .ok_or_else(control::stale)?;
            if status.status == "ready" || status.status == "partial" {
                let (_, visible) = http.library.search_access(&http.control, &current)?;
                let actual = visible.files.get(&path).filter(|actual| actual.id == file.id && actual.revision == file.revision)
                    .ok_or_else(control::stale)?;
                let actual = actual.clone();
                let verify_http = http.clone();
                let verify_service = service.clone();
                let caller = current.clone();
                let verify_disconnect = disconnected.clone();
                tokio::task::spawn_blocking(move || {
                    let check = || verify_http.control.read_scoped(&caller, |_, _| {
                        if verify_service.cli.access_version() != version || !verify_service.cli.access().enabled { return Err(control::stale()); }
                        Ok(())
                    });
                    let (sha, _) = crate::enterprise::library::checksum_prepositioned(&actual.path, &verify_disconnect, check)
                        .map_err(|_| control::stale())?;
                    if actual.sha256 != sha { return Err(control::stale()); }
                    Ok::<_, anyhow::Error>(())
                }).await??;
                http.library.writable_folder(&http.control, &current, &folder).map_err(|_| control::stale())?;
                if disconnected.is_cancelled() || service.cli.access_version() != version || !service.cli.access().enabled {
                    return Err(control::stale());
                }
                return Ok(json!(Response::Added(AddOutput {path:path.clone(),index_status:status.status,cli_authorized:true})));
            }
            if status.status == "error" {
                return Err(super::Rejected(409, "index_failed", if restored { "文件已恢复，但索引失败，请在网页中查看详情" } else { "文件已添加，但索引失败，请在网页中查看详情" }).into());
            }
            tokio::select! {
                _ = disconnected.cancelled() => return Err(control::stale()),
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(input.timeout), wait).await
        .map_err(|_| super::Rejected(408, "index_wait_timeout", if restored { "文件已恢复，但等待索引超时；索引可能仍在继续" } else { "文件已添加，但等待索引超时；索引可能仍在继续" }))?
}

async fn search(
    http: &Http,
    caller: &Scope,
    input: Input,
    id: &str,
    disconnected: &CancellationToken,
) -> Result<Value> {
    let Command::Search { paths, exclude, query, max_results, content, timeout, mode, max_hops } = input.command else {
        return Err(control::denied());
    };
    ensure!((1..=100).contains(&max_results) && (1..=86400).contains(&timeout)
        && max_hops.is_none_or(|hops| hops <= 2), "搜索参数超出允许范围");
    let requested = if paths.is_empty() { vec![input.path] } else { paths };
    let requested = requested.iter().map(|path| directory(path)).collect::<Result<Vec<_>>>()?;
    let (service, visible) = http.library.search_access(&http.control, caller)?;
    let access = KeyScope::enterprise_cli(http.control.clone(), caller.clone(), visible, service.cli.clone())
        .map_err(|_| control::denied())?;
    let selected = access.resolve(&service.store, &requested).map_err(|_| control::denied())?;
    if selected.is_empty() { return Err(control::denied()); }
    http.control.write_scoped(caller, |db, scope| {
        control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), id, "cli_search", &scope.tenant_id)
    })?;
    let search = SearchRequest { query, exclude, mode:match mode { SearchMode::Fast => "fast", SearchMode::Deep => "deep" }.into(),
        paths:selected.clone(), limit:max_results };
    let cancel = CancellationToken::new();
    let _stop_on_drop = cancel.clone().drop_guard();
    let started = Instant::now();
    let id = id.to_owned();
    let guard = access.clone();
    let result = guarded_cli(http, caller, disconnected, &cancel, &guard, async {
        let _permit = tokio::select! {
            _ = cancel.cancelled() => return Err(control::stale()),
            permit = service.requests.clone().acquire_owned() => permit?,
        };
        let run = search_with_store(service.store.clone(), service.model_http(), service.data_dir.clone(),
            search, access, cancel.clone(), started, id, SearchExecution {
                max_hops, all_excerpts:true, original_paths:true,
            });
        let result = tokio::time::timeout(Duration::from_secs(timeout), run).await
            .map_err(|_| anyhow::anyhow!("搜索超时，请增加 --timeout 或缩小范围"))?
            .map_err(|error| anyhow::anyhow!(error.message))?;
        let result: SearchResultValue = serde_json::from_value(result)?;
        let results = result.results.into_iter().map(|hit| SearchResult {
            heading:hit.heading, path:hit.path.clone(), absolute_path:hit.path,
            start_line:hit.start_line, end_line:hit.end_line,
            content:content.then_some(hit.content), matched_lines:Vec::new(),
        }).collect();
        Ok(Response::Search(SearchOutput { protocol_version:VERSION, scope:selected[0].clone(),
            scopes:selected, results, truncated:result.truncated, warnings:Vec::new() }))
    }).await?;
    Ok(json!(result))
}

async fn match_files(
    http: &Http,
    caller: &Scope,
    input: Input,
    id: &str,
    disconnected: &CancellationToken,
) -> Result<Value> {
    let Command::Match(requested) = input.command else { return Err(control::denied()) };
    ensure!(requested.max_results.is_none_or(|limit| (1..=10000).contains(&limit))
        && (1..=86400).contains(&requested.timeout)
        && requested.options.before_context <= 1000 && requested.options.after_context <= 1000,
        "搜索参数超出允许范围");
    let paths = if requested.paths.is_empty() { vec![input.path] } else { requested.paths.clone() };
    let paths = paths.iter().map(|path| directory(path)).collect::<Result<Vec<_>>>()?;
    let (service, visible) = http.library.search_access(&http.control, caller)?;
    let access = KeyScope::enterprise_cli(http.control.clone(), caller.clone(), visible, service.cli.clone())
        .map_err(|_| control::denied())?;
    let selected = access.resolve(&service.store, &paths).map_err(|_| control::denied())?;
    if selected.is_empty() { return Err(control::denied()); }
    let files = access.enterprise_walk_files(&selected).ok_or_else(control::denied)?
        .map_err(|_| control::denied())?;
    http.control.write_scoped(caller, |db, scope| {
        control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), id, "cli_match", &scope.tenant_id)
    })?;
    let cancel = CancellationToken::new();
    let _stop_on_drop = cancel.clone().drop_guard();
    let guard = access.clone();
    let result = guarded_cli(http, caller, disconnected, &cancel, &guard, async {
        let _permit = tokio::select! {
            _ = cancel.cancelled() => return Err(control::stale()),
            permit = service.requests.clone().acquire_owned() => permit?,
        };
        let tools = crate::sag_mcp::SagTools {
            created_files: None,
            store:service.store.clone(), http:service.model_http(), data_dir:service.data_dir.clone(),
            settings:service.store.settings()?, scope:files, references:Vec::new(), enabled:Vec::new(),
            cancel:cancel.clone(), progress:std::sync::Arc::new(|_, _, _| {}),
        };
        let timeout = requested.timeout;
        let bases = selected.iter().map(PathBuf::from).collect();
        let task = tokio::task::spawn_blocking(move || crate::cli_match::run(tools, bases, requested));
        let output = tokio::time::timeout(Duration::from_secs(timeout), task).await
            .map_err(|_| anyhow::anyhow!("搜索超时，请增加 --timeout 或缩小范围"))???;
        access.enterprise_walk_files(&selected).ok_or_else(control::denied)?
            .map_err(|_| control::stale())?;
        Ok(Response::Matches(output))
    }).await?;
    Ok(json!(result))
}
