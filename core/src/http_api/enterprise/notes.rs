use super::{control, Http, Scope, SearchAccess, SourceRevision, Upload};
use crate::{enterprise::library::ManagedFile, notes, service::Service, store};
use anyhow::{Context, Result};
use rusqlite::OptionalExtension;
use sag_protocol::types::{NoteDetail, NoteSummary};
use serde::Deserialize;
use std::{collections::HashSet, io::Write};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Save {
    conversation_id: String,
    message_index: usize,
    folder_id: String,
    file_name: Option<String>,
    operation_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Verify {
    files: Vec<String>,
}

fn source_id(access: &SearchAccess, path: &str) -> Option<String> {
    let original = access.documents.get(path).map(String::as_str).unwrap_or(path);
    access.files.get(original).map(|file| file.id.clone())
}

// Only server-created notes have trusted source metadata. Check every anchor
// before Store::note or verify_notes can read a source passage from disk.
fn trusted(service: &Service, access: &SearchAccess, file: &ManagedFile) -> Result<bool> {
    let connection = service.store.connection();
    let sources: Option<String> = connection.query_row(
        "SELECT sources FROM enterprise_note_dependencies WHERE file_id=? AND revision=?",
        rusqlite::params![file.id, file.revision], |row| row.get(0),
    ).optional()?;
    let Some(sources) = sources else { return Ok(false) };
    let dependencies: Vec<SourceRevision> = serde_json::from_str(&sources)?;
    if dependencies.iter().any(|source| !access.has_current_source(source)) { return Ok(false); }
    let ids: HashSet<_> = dependencies.iter().map(|source| source.file_id.as_str()).collect();
    let mut query = connection.prepare("SELECT s.path,s.display_path,s.hash FROM note_sources s JOIN notes n ON n.document_id=s.note_id WHERE n.path=?")?;
    let rows = query.query_map([store::path_text(&file.path)?], |row| Ok((row.get::<_,String>(0)?,row.get::<_,Option<String>>(1)?,row.get::<_,String>(2)?)))?;
    for row in rows {
        let (path, display, hash) = row?;
        let Some(id) = source_id(access, &path) else { return Ok(false) };
        if !ids.contains(id.as_str()) || !dependencies.iter().any(|source| source.file_id == id && source.indexed_sha256 == hash)
            || display.as_deref().is_some_and(|path| source_id(access,path).as_deref()!=Some(id.as_str())) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn summary(access: &SearchAccess, mut note: NoteSummary, file: &ManagedFile) -> NoteSummary {
    note.path = file.id.clone();
    note.scope = note.scope.into_iter().filter_map(|path| {
        access.folders.get(&path).cloned().or_else(|| source_id(access, &path))
    }).collect();
    note.parse_error = note.parse_error.map(|_| "笔记格式无法解析".into());
    note
}

fn detail(service: &Service, access: &SearchAccess, file: &ManagedFile) -> Result<NoteDetail> {
    if !trusted(service, access, file)? { return Err(control::missing()); }
    let mut note = service.store.note(&store::path_text(&file.path)?)?;
    note.summary = summary(access, note.summary, file);
    for status in &mut note.sources {
        let id = source_id(access, &status.source.path).ok_or_else(control::missing)?;
        status.source.path = id.clone();
        status.source.display_path = status.source.display_path.as_ref().map(|_| id);
    }
    Ok(note)
}

fn find<'a>(access: &'a SearchAccess, id: &str) -> Result<&'a ManagedFile> {
    access.files.values().find(|file| file.id == id).ok_or_else(control::missing)
}

pub(super) fn list(http: &Http, caller: &Scope) -> Result<Vec<NoteSummary>> {
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let mut notes = Vec::new();
    for note in service.store.notes(None)? {
        if let Some(file) = access.files.get(&note.path) {
            if trusted(&service, &access, file)? { notes.push(summary(&access, note, file)); }
        }
    }
    http.control.read_scoped(caller, |_, _| Ok(()))?;
    Ok(notes)
}

pub(super) fn get(http: &Http, caller: &Scope, id: &str) -> Result<NoteDetail> {
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let note = detail(&service, &access, find(&access, id)?)?;
    http.control.read_scoped(caller, |_, _| Ok(()))?;
    Ok(note)
}

pub(super) fn verify(http: &Http, caller: &Scope, input: Verify) -> Result<Vec<NoteSummary>> {
    if input.files.len() > 100 { return Err(control::invalid()); }
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let files = input.files.iter().map(|id| find(&access,id)).collect::<Result<Vec<_>>>()?;
    for file in &files { if !trusted(&service, &access, file)? { return Err(control::missing()); } }
    let paths = files.iter().map(|file| store::path_text(&file.path)).collect::<Result<Vec<_>>>()?;
    let checked = service.store.verify_notes(&paths)?;
    http.control.read_scoped(caller, |_, _| Ok(()))?;
    Ok(checked.into_iter().zip(files).map(|(note,file)| summary(&access,note,file)).collect())
}

pub(super) fn save(http: &Http, caller: &Scope, input: Save, request: &str) -> Result<NoteDetail> {
    let tenant_lock = http.tenant_history_lock(caller)?;
    let _tenant_access = tenant_lock.try_read().map_err(|_| control::stale())?;
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let history_lock = http.history_lock(caller)?;
    let _history_access = history_lock.try_read().map_err(|_| control::stale())?;
    let mut chat = http.library.chat(&http.control, caller, &service, &access, &input.conversation_id)?;
    // Local-only access above already rejects a remote dependency. Also reject
    // unsupported historical turns whose scope or evidence has no local proof.
    for (turn, sources) in chat.conversation.messages.iter().zip(&chat.sources).take(input.message_index.saturating_add(1)) {
        if sources.iter().any(|s|s.shared.is_some()) || turn.scope.iter().chain(&turn.references).any(|s|SearchAccess::is_shared(s))
            || turn.evidence.iter().any(|c|!sources.iter().any(|s|s.file_id==c.path && s.indexed_sha256==c.hash)) {
            return Err(control::denied());
        }
    }
    let message = chat.conversation.messages.get(input.message_index).ok_or_else(control::missing)?;
    if message.status != "complete" || message.answer.trim().is_empty() || message.help { return Err(control::invalid()); }
    let mut dependencies = Vec::new();
    for source in chat.sources.iter().take(input.message_index + 1).flatten() {
        if !dependencies.iter().any(|other: &SourceRevision| other.file_id == source.file_id) { dependencies.push(source.clone()); }
    }
    let folder = http.library.writable_folder(&http.control, caller, &input.folder_id)?;
    let name = match input.file_name.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        Some(name) => if name.to_lowercase().ends_with(".md") { name.to_owned() } else { format!("{name}.md") },
        None => {
            let name = notes::file_name(&message.question);
            let mut candidate = name.clone();
            let stem = name.trim_end_matches(".md");
            let mut suffix = 2;
            while folder.join(&candidate).exists() { candidate = format!("{stem} {suffix}.md"); suffix += 1; }
            candidate
        }
    };
    let (answer, kept) = notes::renumber_citations(&message.answer, &message.evidence);
    let sources = kept.iter().enumerate().map(|(index, candidate)| {
        let original = candidate.source_path.as_deref().unwrap_or(&candidate.path);
        let file = access.files.get(original).or_else(|| access.files.values().find(|file| file.id == candidate.path))
            .ok_or_else(control::missing)?;
        let original = store::path_text(&file.path)?;
        let document = access.documents.iter().find(|(_, source)| *source == &original)
            .map(|(path,_)| path).ok_or_else(control::missing)?;
        if access.document_hashes.get(&file.id) != Some(&candidate.hash) { return Err(control::stale()); }
        let mut resolved = (*candidate).clone();
        resolved.path = document.clone();
        let display = (document != &original).then_some(original);
        Ok(notes::source_from_candidate(index + 1, &resolved, display))
    }).collect::<Result<Vec<_>>>()?;
    let scope = message.scope.iter().filter_map(|id| {
        access.folders.iter().find(|(_, value)| *value == id).map(|(path,_)|path.clone())
            .or_else(|| access.files.iter().find(|(_,file)| &file.id == id).map(|(path,_)|path.clone()))
    }).collect();
    let header = notes::NoteHeader { question:message.question.clone(), asked_at:message.created_at,
        model:message.model.clone(), scope, sources };
    let body = notes::render(&header, &folder, &answer, service.store.settings()?.language == "en");
    let mut staged = http.library.staging(&http.control, caller, &input.folder_id)?;
    staged.write_all(body.as_bytes())?;
    staged.as_file().sync_all()?;
    let saved = http.library.upload_note(&http.control, caller, Upload { folder_id:input.folder_id,
        name, operation_id:input.operation_id, replace:None }, staged, request, dependencies)?;
    let path = folder.join(&saved.name);
    let root = service.store.roots()?.into_iter().find(|root| path.starts_with(&root.path)).context("资料目录尚未接入索引")?;
    service.store.index_file(&root.path, &path, service.store.settings()?.retrieval.chunk_chars)?;
    let fresh = http.control.scope(&caller.session, &caller.tenant_id, caller.session.scope_version)?;
    let (_, access) = http.library.search_access(&http.control, &fresh)?;
    let path_text = store::path_text(&path)?;
    if chat.conversation.messages[input.message_index].note_path.as_deref() != Some(&path_text) {
        chat.conversation.messages[input.message_index].note_path = Some(path_text);
        http.library.save_chat(&http.control, &fresh, &service, &access, &chat, request)?;
    }
    let result = detail(&service, &access, find(&access, &saved.id)?)?;
    http.control.read_scoped(&fresh, |_, _| Ok(()))?;
    Ok(result)
}
