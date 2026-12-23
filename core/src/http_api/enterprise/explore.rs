use super::{control, guarded, workspace, CancellationToken, Http, Scope, SearchAccess, SourceRevision};
use crate::{explore::Explorer, service::Service};
use anyhow::Result;
use sag_protocol::explore::ExploreDocument;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Arc, time::Instant};

#[derive(Clone)]
pub(super) struct GraphTicket {
    session: String,
    tenant: String,
    scope_version: i64,
    acl_version: i64,
    folder: String,
    path: String,
    created: Instant,
    explorer: Arc<Explorer>,
    sources: Vec<SourceRevision>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Overview {
    scope: String,
    query: String,
    visible: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Graph { scope: String }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence { scope: String, snapshot: String, source: i64, target: i64 }

fn scoped(http: &Http, caller: &Scope, folder: &str) -> Result<(Arc<Service>, SearchAccess, String, Vec<SourceRevision>, HashSet<String>)> {
    let (service, mut access) = http.library.search_access(&http.control, caller)?;
    let path = access.folders.iter().find(|(_,id)| id.as_str() == folder)
        .map(|(path,_)| path.clone()).ok_or_else(control::missing)?;
    access.restrict(&[folder.to_owned()])?;
    let mut sources = Vec::new();
    let mut paths = HashSet::new();
    for (path, file) in &access.files {
        let Some(hash) = access.document_hashes.get(&file.id) else { continue };
        let source = SourceRevision {shared:None,file_id:file.id.clone(),revision:file.revision,
            sha256:file.sha256.clone(),indexed_sha256:hash.clone()};
        if access.has_source(&source) { paths.insert(path.clone()); sources.push(source); }
    }
    sources.sort_by(|a,b| a.file_id.cmp(&b.file_id));
    Ok((service, access, path, sources, paths))
}

fn document(access: &SearchAccess, value: &mut ExploreDocument) -> Result<()> {
    let file = access.files.get(&value.path).ok_or_else(control::stale)?;
    if access.document_hashes.get(&file.id) != Some(&value.hash) { return Err(control::stale()); }
    value.path = file.id.clone();
    value.name = file.name.clone();
    Ok(())
}

pub(super) async fn overview(http: &Http, caller: &Scope, input: Overview, disconnect: &CancellationToken) -> Result<Value> {
    let (service, access, path, _, files) = scoped(http,caller,&input.scope)?;
    let explorer = Explorer::authorized(service.store.clone(),files);
    let cancel = CancellationToken::new();
    let mut value = guarded(http,caller,disconnect,&cancel,async move {
        Ok(tokio::task::spawn_blocking(move || explorer.overview(&path,&input.query,&input.visible)).await??)
    }).await?;
    value.scope = input.scope;
    for item in value.documents.iter_mut().chain(&mut value.known_documents) { document(&access,item)?; }
    http.control.read_scoped(caller,|_,_|Ok(()))?;
    Ok(json!(value))
}

pub(super) async fn graph(http: &Http, caller: &Scope, input: Graph, disconnect: &CancellationToken) -> Result<Value> {
    let (service, access, path, sources, files) = scoped(http,caller,&input.scope)?;
    let explorer = Arc::new(Explorer::authorized(service.store.clone(),files));
    let worker = explorer.clone();
    let directory = path.clone();
    let cancel = CancellationToken::new();
    let worker_cancel = cancel.clone();
    let mut value = guarded(http,caller,disconnect,&cancel,async move {
        Ok(tokio::task::spawn_blocking(move || worker.graph(&directory,&worker_cancel)).await??)
    }).await?;
    for item in &mut value.documents { document(&access,item)?; }
    value.scope = input.scope.clone();
    let ticket = GraphTicket { session:caller.session.digest.clone(),tenant:caller.tenant_id.clone(),
        scope_version:caller.session.scope_version,acl_version:caller.acl_version,folder:input.scope,path,
        created:Instant::now(),explorer,sources };
    let mut graphs = http.graphs.lock().map_err(|_| control::stale())?;
    graphs.retain(|_,ticket| ticket.created.elapsed().as_secs() < 1800);
    if graphs.len() >= 16 {
        if let Some(oldest) = graphs.iter().min_by_key(|(_,ticket)| ticket.created).map(|(id,_)|id.clone()) { graphs.remove(&oldest); }
    }
    graphs.insert(value.snapshot.clone(),ticket);
    drop(graphs);
    http.control.read_scoped(caller,|_,_|Ok(()))?;
    Ok(json!(value))
}

pub(super) async fn evidence(http: &Http, caller: &Scope, input: Evidence, disconnect: &CancellationToken) -> Result<Value> {
    let ticket = http.graphs.lock().map_err(|_| control::stale())?.get(&input.snapshot).cloned()
        .ok_or_else(control::missing)?;
    if ticket.session != caller.session.digest || ticket.tenant != caller.tenant_id
        || ticket.scope_version != caller.session.scope_version || ticket.acl_version != caller.acl_version
        || ticket.folder != input.scope || ticket.created.elapsed().as_secs() >= 1800 { return Err(control::missing()); }
    let (_, access, _, _, _) = scoped(http,caller,&input.scope)?;
    if ticket.sources.iter().any(|source| !access.has_source(source)) { return Err(control::stale()); }
    let cancel = CancellationToken::new();
    let mut value = guarded(http,caller,disconnect,&cancel,async move {
        Ok(tokio::task::spawn_blocking(move || ticket.explorer.evidence(&ticket.path,&input.snapshot,input.source,input.target)).await??)
    }).await?;
    document(&access,&mut value.left)?;
    document(&access,&mut value.right)?;
    for pair in &mut value.pairs {
        pair.left = workspace::candidate(&access,&pair.left)?;
        pair.right = workspace::candidate(&access,&pair.right)?;
    }
    http.control.read_scoped(caller,|_,_|Ok(()))?;
    Ok(json!(value))
}
