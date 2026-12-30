use super::{
    control, header, Arc, BodyExt, Bytes, CancellationToken, Duration, Frame, Http, HttpResponse,
    Instant, QuestionDraft, Response, Scope, SearchAccess, StoredChat, StreamBody,
};
use anyhow::Result;
use rusqlite::OptionalExtension;
use sag_protocol::{
    types::{Candidate, Conversation, Draft, FileInfo, ModelConfig, Root, Settings},
    IndexFileLog, IndexHistory, IndexHistoryLog,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, convert::Infallible, path::Path};

pub(super) async fn clear_chats(http: &Http, caller: &Scope, request: &str) -> Result<Value> {
    let tenant_lock = http.tenant_history_lock(caller)?;
    let _tenant_access = tenant_lock.read().await;
    let service = http.library.service(&http.control, caller)?;
    let history_lock = http.history_lock(caller)?;
    let _exclusive = history_lock.try_write().map_err(|_| {
        super::Rejected(409, "conversation_busy", "请先停止正在进行的问答，再清空所有对话")
    })?;
    let photos = http.library.member_photos(&http.control, caller, &service)?;
    http.control.write_scoped(caller, |db, scope| {
        let mut connection = service.store.connection();
        connection.execute_batch("PRAGMA secure_delete=ON")?;
        let tx = connection.transaction()?;
        let saved: Option<String> = tx.query_row("SELECT value FROM drafts WHERE path=?",
            [format!("enterprise-question:{}",scope.member_id)],|row|row.get(0)).optional()?;
        let draft = match saved {
            Some(saved) => {
                let record: Draft = serde_json::from_str(&saved)?;
                serde_json::from_str::<QuestionDraft>(&record.body)?
            }
            None => QuestionDraft::default(),
        };
        let messages = {
            let mut query = tx.prepare("SELECT c.messages FROM conversations c JOIN enterprise_conversations e ON e.id=c.id WHERE e.member_id=?")?;
            let rows = query.query_map([&scope.member_id], |row| row.get::<_,String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut images = Vec::new();
        for messages in messages {
            let turns: Vec<sag_protocol::types::Message> = serde_json::from_str(&messages)?;
            for image in turns.into_iter().flat_map(|turn| turn.images) {
                if !crate::chat_image::valid_id(&image.id) { return Err(control::invalid()); }
                if !draft.images.contains(&image.id) && !images.contains(&image.id) { images.push(image.id); }
            }
        }
        tx.execute("DELETE FROM conversations WHERE id IN (SELECT id FROM enterprise_conversations WHERE member_id=?)", [&scope.member_id])?;
        tx.commit()?;
        control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"member_history_cleared",&scope.member_id)?;
        for batch in images.chunks(4) { crate::chat_image::discard(&photos,batch)?; }
        Ok(())
    })?;
    let busy: i64 = service.store.connection().query_row("PRAGMA wal_checkpoint(TRUNCATE)",[],|row|row.get(0))?;
    if busy != 0 { anyhow::bail!("对话已删除，但数据库日志仍在使用，请稍后再次清空以完成清理"); }
    let _ = service.events.send((None,sag_protocol::EventEnvelope { request_id:Some(request.to_owned()), event:sag_protocol::ServiceEvent::DataChanged }));
    Ok(Value::Null)
}

pub(super) fn events(
    http: Arc<Http>,
    caller: Scope,
    disconnected: CancellationToken,
) -> Result<HttpResponse> {
    let service = http.library.service(&http.control, &caller)?;
    let receiver = service.events.subscribe();
    let frames = futures_util::stream::unfold(
        (receiver, http, caller, disconnected, true),
        |(mut receiver, http, caller, disconnected, first)| async move {
            let data = if first {
                ": connected\n\n"
            } else {
                loop {
                    let event = tokio::select! {
                        _ = disconnected.cancelled() => return None,
                        _ = tokio::time::sleep(Duration::from_secs(10)) => break ": heartbeat\n\n",
                        event = receiver.recv() => event,
                    };
                    match event {
                        Ok((None, envelope))
                            if matches!(
                                envelope.event,
                                sag_protocol::ServiceEvent::DataChanged
                            ) =>
                        {
                            break "data: {\"event\":\"data-changed\",\"payload\":null}\n\n";
                        }
                        Ok((None, envelope))
                            if matches!(envelope.event, sag_protocol::ServiceEvent::SettingsChanged) =>
                        {
                            break "data: {\"event\":\"settings-changed\",\"payload\":null}\n\n";
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            break "data: {\"event\":\"data-changed\",\"payload\":null}\n\n";
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                        _ => {}
                    }
                }
            };
            if http.control.read_scoped(&caller, |_, _| Ok(())).is_err() {
                return None;
            }
            Some((
                Ok::<_, Infallible>(Frame::data(Bytes::from_static(data.as_bytes()))),
                (receiver, http, caller, disconnected, false),
            ))
        },
    );
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-store")
        .body(StreamBody::new(frames).boxed())?)
}

pub(super) fn candidate(access: &SearchAccess, source: &Candidate) -> Result<Candidate> {
    if source.path.starts_with("sag-help/") {
        let mut public = source.clone();
        public.source_path = None;
        public.figures.clear();
        return Ok(public);
    }
    let original = source.source_path.as_deref().unwrap_or(&source.path);
    let file = access.files.get(original).ok_or_else(control::stale)?;
    let converted = access
        .documents
        .iter()
        .any(|(document, source)| source == original && document != source);
    let mut public = source.clone();
    public.path = file.id.clone();
    public.source_path = converted.then(|| file.id.clone());
    public.title = file.name.clone();
    public.figures.retain_mut(|figure| {
        let Some(asset) = access.figure_asset(&file.id, file.revision, &figure.id) else { return false };
        if Path::new(&figure.path).canonicalize().ok().as_ref() != Some(&asset.path) { return false; }
        figure.path = format!("figure:{}/{}/{}", file.id, file.revision, figure.id);
        true
    });
    Ok(public)
}

#[derive(Serialize)]
pub(super) struct BrowserConversation {
    #[serde(flatten)]
    conversation: Conversation,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared: Option<bool>,
}

pub(super) fn conversation(access: &SearchAccess, chat: &StoredChat) -> Result<BrowserConversation> {
    let mut public = chat.conversation.clone();
    for message in &mut public.messages {
        message.evidence = message
            .evidence
            .iter()
            .map(|item| candidate(access, item))
            .collect::<Result<_>>()?;
        for image in &mut message.images {
            image.path = format!("attachment:{}/{}", public.id, image.id);
        }
        message.image_data.clear();
        message.note_path = message.note_path.as_deref()
            .and_then(|path| access.files.get(path)).map(|file| file.id.clone());
        for call in &mut message.tool_calls {
            call.result = None;
            call.error = call.error.as_ref().map(|_| "工具执行未完成".into());
        }
    }
    // Uncited and previous sources are covered by the same restriction as note saving.
    let shared = chat.sources.iter().flatten().any(|s| s.shared.is_some());
    Ok(BrowserConversation { conversation: public, shared: shared.then_some(true) })
}

pub(super) struct ChatUndo {
    caller: Scope,
    chat: StoredChat,
    created: Instant,
}

pub(super) fn remember_chat(http: &Http, caller: &Scope, chat: StoredChat) -> String {
    let token = control::id();
    let mut undo = http.undo.lock().unwrap();
    undo.retain(|_, entry| entry.created.elapsed().as_secs() < 30);
    if undo.len() >= 16 {
        if let Some(oldest) = undo
            .iter()
            .min_by_key(|(_, entry)| entry.created)
            .map(|(id, _)| id.clone())
        {
            undo.remove(&oldest);
        }
    }
    undo.insert(
        token.clone(),
        ChatUndo {
            caller: caller.clone(),
            chat,
            created: Instant::now(),
        },
    );
    token
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UndoChat {
    undo: String,
}

pub(super) fn undo_chat(
    http: &Http,
    caller: &Scope,
    input: UndoChat,
    request: &str,
) -> Result<Value> {
    let mut entry = {
        let mut undo = http.undo.lock().unwrap();
        let entry = undo.get(&input.undo).ok_or_else(control::missing)?;
        if entry.caller.session.digest != caller.session.digest
            || entry.caller.session.scope_version != caller.session.scope_version
            || entry.caller.member_id != caller.member_id
            || entry.created.elapsed().as_secs() >= 30
        {
            return Err(control::missing());
        }
        undo.remove(&input.undo).unwrap()
    };
    let (service, access) = http.library.browser_access(&http.control, caller)?;
    let current = http.library.chat(
        &http.control,
        caller,
        &service,
        &access,
        &entry.chat.conversation.id,
    )?;
    if entry.chat.version.map(|version| version + 1) != current.version {
        return Err(control::conflict());
    }
    entry.chat.version = current.version;
    entry.chat.conversation.updated = crate::store::now();
    http.library.save_chat(
        &http.control,
        caller,
        &service,
        &access,
        &entry.chat,
        request,
    )?;
    Ok(json!(conversation(&access, &entry.chat)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EditChat {
    id: String,
    title: Option<String>,
    deleted: Option<bool>,
    remove_turn: Option<usize>,
    updated: Option<i64>,
}

pub(super) fn edit_chat(
    http: &Http,
    caller: &Scope,
    input: EditChat,
    request: &str,
) -> Result<Value> {
    let (service, access) = http.library.browser_access(&http.control, caller)?;
    let mut chat = http.library.chat_record(
        &http.control,
        caller,
        &service,
        &access,
        &input.id,
        input.deleted == Some(false),
    )?;
    let mut prior = None;
    if let Some(index) = input.remove_turn {
        if Some(chat.conversation.updated) != input.updated
            || index >= chat.conversation.messages.len()
        {
            return Err(control::conflict());
        }
        prior = Some(chat.clone());
        chat.conversation.messages.remove(index);
        chat.sources.remove(index);
    }
    if let Some(title) = input.title {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(control::invalid());
        }
        chat.conversation.title = title.to_owned();
    }
    if let Some(deleted) = input.deleted {
        chat.conversation.deleted = deleted;
    }
    chat.conversation.updated = crate::store::now();
    http.library
        .save_chat(&http.control, caller, &service, &access, &chat, request)?;
    Ok(
        json!({"conversation":conversation(&access,&chat)?,
        "undo":prior.map(|chat| remember_chat(http, caller, chat))}),
    )
}

pub(super) fn chats(http: &Http, caller: &Scope) -> Result<Value> {
    let (service, access) = http.library.browser_access(&http.control, caller)?;
    let items = http.library.chats(&http.control, caller)?;
    let mut conversations = Vec::new();
    for (id, _) in items {
        let chat = http
            .library
            .chat(&http.control, caller, &service, &access, &id)?;
        conversations.push(conversation(&access, &chat)?);
    }
    access.check(&http.control,caller)?;
    Ok(json!(conversations))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EditDraft {
    path: String,
    target: Option<String>,
    draft: Option<Draft>,
}

#[derive(Serialize, Deserialize)]
struct OwnedDraft {
    target: String,
    draft: Draft,
}

pub(super) fn editor_drafts(
    http: &Http,
    caller: &Scope,
    change: Option<EditDraft>,
) -> Result<Value> {
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let writable: Vec<_> = http
        .library
        .folders(&http.control, caller)?
        .into_iter()
        .filter(|folder| folder.level >= 2)
        .map(|folder| folder.id)
        .collect();
    let may_edit = |target: &String| {
        writable.contains(target)
            || access
                .files
                .values()
                .any(|file| &file.id == target && writable.contains(&file.folder_id))
    };
    let prefix = format!("member-draft:{}/", caller.member_id);
    if let Some(input) = change {
        let key = format!("{prefix}{}", crate::store::hash(input.path.as_bytes()));
        return http.control.write_scoped(caller, |_, _| {
            let db = service.store.connection();
            if let Some(draft) = input.draft {
                let target = input.target.filter(may_edit).ok_or_else(control::denied)?;
                if draft.path != input.path {
                    return Err(control::invalid());
                }
                db.execute("INSERT INTO drafts VALUES(?1,?2) ON CONFLICT(path) DO UPDATE SET value=excluded.value",
                    rusqlite::params![key,serde_json::to_string(&OwnedDraft {target,draft})?])?;
            } else {
                db.execute("DELETE FROM drafts WHERE path=?", [key])?;
            }
            Ok(Value::Null)
        });
    }
    http.control.read_scoped(caller, |_, _| {
        let db = service.store.connection();
        let mut stmt =
            db.prepare("SELECT value FROM drafts WHERE substr(path,1,?1)=?2 ORDER BY rowid DESC")?;
        let rows = stmt.query_map(rusqlite::params![prefix.len(), prefix], |row| {
            row.get::<_, String>(0)
        })?;
        let mut drafts = Vec::new();
        for row in rows {
            let owned: OwnedDraft = serde_json::from_str(&row?)?;
            if may_edit(&owned.target) {
                drafts.push(owned.draft);
            }
        }
        Ok(json!(drafts))
    })
}

fn member_settings(service: &crate::service::Service) -> Result<Settings> {
    let actual = service.store.settings()?;
    let model = |name, value: ModelConfig| -> Result<ModelConfig> {
        Ok(ModelConfig {
            use_full_url: false,
            jev_mapping: None,
            url: String::new(),
            model: value.model,
            models: value.models,
            auth_mode: value.auth_mode,
            has_key: crate::models::has_secret(&service.data_dir, name)?,
            reasoning_effort: value.reasoning_effort,
        })
    };
    Ok(Settings {
        answer: model("answer", actual.answer)?,
        jev: model("jev", actual.jev)?,
        answer_context_tokens: actual.answer_context_tokens,
        show_index_details: true,
        search_summary_enabled: actual.search_summary_enabled,
        search_summary_model: actual.search_summary_model,
        search_summary_sources: actual.search_summary_sources,
        ..Settings::default()
    })
}

pub(super) fn snapshot(http: &Http, caller: &Scope) -> Result<Value> {
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let mut folders = http.library.folders(&http.control, caller)?;
    folders.retain(|folder| access.folders.values().any(|id| id == &folder.id));
    let top: Vec<_> = folders
        .iter()
        .filter(|folder| folder.parent_id.is_none())
        .collect();
    let root_for = |path: &str| {
        access
            .folders
            .iter()
            .filter(|(directory, id)| {
                top.iter().any(|folder| &folder.id == *id) && Path::new(path).starts_with(directory)
            })
            .max_by_key(|(directory, _)| directory.len())
            .map(|(_, id)| id.clone())
    };
    let to_id = |path: &str| {
        let original = access.documents.get(path).map_or(path, String::as_str);
        access.files.get(original).map(|file| file.id.clone())
    };

    let files = service
        .store
        .files()?
        .into_iter()
        .filter_map(|info| to_id(&info.path).map(|id| (id, info)))
        .collect::<HashMap<_, _>>();
    // Keep the converted document's logical identity while its new contents
    // are being indexed. Do not expose a previous conversion after a source
    // replacement with a different checksum.
    let converted = {
        let db = service.store.connection();
        let mut query = db.prepare("SELECT c.source FROM conversions c JOIN managed_files f ON f.path=c.source
            WHERE c.valid=1 AND f.state='active' AND substr(c.source_hash,-64)=f.sha256")?;
        let paths = query.query_map([], |row| row.get::<_,String>(0))?
            .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
        paths
    };
    let inventory: Vec<_> = access
        .files
        .values()
        .map(|file| {
            let indexed: Option<FileInfo> = files
                .get(&file.id)
                .filter(|_| access.document_hashes.contains_key(&file.id))
                .map(|info| {
                    let mut info = info.clone();
                    info.path = file.id.clone();
                    info.source_path = info.source_path.as_ref().map(|_| file.id.clone());
                    info.index_error = info.index_error.as_ref().map(|_| "索引处理失败".into());
                    info
                });
            json!({"id":file.id,"name":file.name,"folder_id":file.folder_id,
            "sha256":file.sha256,"revision":file.revision,"indexed":indexed,
            "converted":converted.contains(&file.path.to_string_lossy().to_string())})
        })
        .collect();

    let mut status = service.store.index_status()?;
    status.tasks.retain_mut(|task| {
        let Some(id) = root_for(&task.path) else {
            return false;
        };
        task.path = id.clone();
        task.id = format!("{id}:{}", task.kind);
        task.files = task.files.iter().filter_map(|path| to_id(path)).collect();
        task.conversions.retain_mut(|conversion| {
            let Some(id) = to_id(&conversion.path) else {
                return false;
            };
            conversion.path = id;
            true
        });
        // An index task can also traverse independently authorized descendants.
        task.total = 0;
        task.completed = 0;
        task.summary = None;
        true
    });
    status.failed_documents.retain_mut(|failure| {
        let (Some(id), Some(root)) = (to_id(&failure.path), root_for(&failure.path)) else {
            return false;
        };
        failure.root = root;
        failure.path = id;
        failure.error = "索引处理失败".into();
        true
    });
    status.failed_files = status.failed_documents.len();
    status.conversion_states.retain_mut(|state| {
        let (Some(id), Some(root)) = (to_id(&state.source), root_for(&state.source)) else {
            return false;
        };
        state.source = id;
        state.root = root;
        state.error = state.error.as_ref().map(|_| "索引处理失败".into());
        true
    });
    let stored_roots: HashMap<_, _> = service
        .store
        .roots()?
        .into_iter()
        .filter_map(|root| {
            access
                .folders
                .get(&root.path)
                .map(|id| (id.clone(), root.status))
        })
        .collect();
    let mut counts = HashMap::<String, usize>::new();
    for path in access.documents.values().filter_map(|path| root_for(path)) {
        *counts.entry(path).or_default() += 1;
    }
    let roots: Vec<_> = top
        .into_iter()
        .map(|folder| {
            let failed = status
                .failed_documents
                .iter()
                .any(|issue| issue.root == folder.id);
            let state = match stored_roots.get(&folder.id).map(String::as_str) {
                Some("indexing") => "indexing",
                Some("pending") => "pending",
                _ if failed => "partial",
                _ => "ready",
            };
            Root {
                path: folder.id.clone(),
                name: folder.name.clone(),
                status: state.into(),
                count: counts.get(&folder.id).copied().unwrap_or_default(),
                error: failed.then(|| "部分文件索引失败".into()),
            }
        })
        .collect();
    let configurable = http.library.can_configure(&http.control, caller)?;
    let preferences = super::settings::preferences(http, caller)?;
    let answer = service.store.settings()?.answer;
    let mut model_names = answer.models.clone();
    if !answer.model.is_empty() && !model_names.contains(&answer.model) {
        model_names.push(answer.model.clone());
    }
    let reasoning_levels: std::collections::BTreeMap<_, _> = model_names.into_iter().map(|name| {
        let mut config = answer.clone();
        config.model = name.clone();
        (name, crate::models::reasoning_levels(&config))
    }).collect();
    let appearance = if configurable {
        super::settings::view(&service)?
    } else {
        json!(member_settings(&service)?)
    };
    http.control.read_scoped(caller, |_, _| Ok(()))?;
    Ok(
        json!({"folders":folders,"files":inventory,"roots":roots,"status":status,"settings":appearance,"preferences":preferences,"configurable":configurable,"reasoning_levels":reasoning_levels}),
    )
}

pub(super) fn index_history(http: &Http, caller: &Scope, id: Option<i64>) -> Result<Value> {
    let (service, access) = http.library.search_access(&http.control, caller)?;
    let mut records = Vec::<IndexHistory>::new();
    for mut record in service.store.index_history()? {
        if id.is_some_and(|id| id != record.id) {
            continue;
        }
        let Some(folder) = access.folders.get(&record.path) else {
            continue;
        };
        let raw = service
            .store
            .index_history_log(record.id)?
            .raw
            .unwrap_or_default();
        let logs: Vec<_> = raw
            .lines()
            .filter_map(|line| {
                let mut log: IndexFileLog = serde_json::from_str(line).ok()?;
                log.path = access.files.get(&log.path)?.id.clone();
                log.error = log.error.as_ref().map(|_| "索引处理失败".into());
                Some(log)
            })
            .collect();
        if id.is_some() {
            let lines = logs
                .iter()
                .map(serde_json::to_string)
                .collect::<serde_json::Result<Vec<_>>>()?;
            http.control.read_scoped(caller, |_, _| Ok(()))?;
            return Ok(json!(IndexHistoryLog {
                raw: Some(lines.join("\n"))
            }));
        }
        if logs.is_empty() {
            continue;
        }
        record.name = access.names.get(&record.path).cloned().unwrap_or_default();
        record.path = folder.clone();
        record.completed = 0;
        record.total = 0;
        record.summary = None;
        record.status = if logs.iter().any(|log| log.error.is_some()) {
            "partial"
        } else {
            "ready"
        }
        .into();
        record.error = None;
        records.push(record);
    }
    http.control.read_scoped(caller, |_, _| Ok(()))?;
    if id.is_some() {
        return Err(control::missing());
    }
    Ok(json!(records))
}

#[cfg(test)]
mod figure_access_tests {
    use super::*;
    use crate::enterprise::library::ManagedFile;
    use std::{collections::HashMap, fs};

    #[test]
    fn projected_figures_hide_paths_and_require_the_current_visible_source() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let original = root.join("report.pdf");
        fs::write(&original, b"synthetic source").unwrap();
        let output = root.join("report.pdf.md");
        let collector = crate::figures::FigureCollector::new(&output).unwrap();
        let id = collector.add_bytes(&crate::figures::test_png(300, 200, 1), "png", "chart", Some(2)).unwrap().unwrap();
        fs::write(&output, collector.finalize(&format!("evidence <!--sag-figure:{id}-->\n")).unwrap()).unwrap();
        crate::figures::publish(&output).unwrap();
        let figures = crate::figures::manifest_figures(&output, &[(1,1)]).unwrap();
        let source_path = original.to_string_lossy().into_owned();
        let output_path = output.to_string_lossy().into_owned();
        let file = ManagedFile { id:"file-1".into(), folder_id:"folder-1".into(), name:"report.pdf".into(),
            path:original.clone(), sha256:crate::store::hash(b"synthetic source"), revision:7 };
        let mut access = SearchAccess { shared:HashMap::new(), restricted_folders:["folder-1".to_owned()].into(), names:HashMap::new(), files:[(source_path.clone(),file)].into(),
            folders:HashMap::new(), indexed:vec![output_path.clone()],
            documents:[(output_path.clone(),source_path.clone())].into(), document_hashes:[("file-1".into(),"index-hash".into())].into() };
        let foreign = root.join("other-tenant.png");
        fs::write(&foreign, crate::figures::test_png(300,200,2)).unwrap();
        let mut candidate = Candidate { id:1, document_id:1, path:output_path, source_path:Some(source_path.clone()),
            title:"report.pdf.md".into(), heading:String::new(), content:"evidence".into(), start_line:1, end_line:1,
            source_ranges:vec![(1,1)], source_spans:vec![], figures, bm25:0., score:1., previous_score:None,
            table_row:false, order:0, hash:"index-hash".into() };
        candidate.figures.push(sag_protocol::types::FigureRef { id:crate::store::hash(foreign.to_string_lossy().as_bytes())[..16].into(),
            path:foreign.to_string_lossy().into_owned(), caption:"foreign".into(), page:None });
        let projected = super::candidate(&access, &candidate).unwrap();
        assert_eq!(projected.figures.len(), 1);
        assert_eq!(projected.figures[0].path, format!("figure:file-1/7/{id}"));
        assert!(!serde_json::to_string(&projected).unwrap().contains(root.to_str().unwrap()));
        assert!(access.figure_asset("file-1", 7, &id).is_some());
        assert!(access.figure_asset("file-1", 8, &id).is_none());
        assert!(access.figure_asset("other-tenant", 7, &id).is_none());
        // A linked original follows the image folder. A conversion figure follows the source.
        let linked = root.join("linked.png");
        fs::write(&linked, crate::figures::test_png(300,200,3)).unwrap();
        let key = linked.to_string_lossy().into_owned();
        let image_id = crate::store::hash(key.as_bytes())[..16].to_owned();
        access.files.insert(key.clone(), ManagedFile { id:"image".into(), folder_id:"images".into(),
            name:"linked.png".into(), path:linked.clone(), revision:2,
            sha256:crate::enterprise::library::checksum(&linked).unwrap() });
        candidate.figures.push(sag_protocol::types::FigureRef { id:image_id.clone(), path:key,
            caption:"linked".into(), page:None });
        assert_eq!(access.figure_asset("file-1", 7, &image_id).unwrap().path, linked);
        assert_eq!(super::candidate(&access, &candidate).unwrap().figures.len(), 2);
        access.restricted_folders = ["images".to_owned()].into();
        assert!(access.figure_asset("file-1", 7, &image_id).is_none());
        let restricted = super::candidate(&access, &candidate).unwrap();
        assert_eq!(restricted.figures.len(), 1);
        assert_eq!(restricted.figures[0].path, format!("figure:file-1/7/{id}"));
        access.restricted_folders.clear();
        fs::write(&linked, crate::figures::test_png(300,200,4)).unwrap();
        assert!(access.figure_asset("file-1", 7, &image_id).is_none());
        access.files.remove(&source_path);
        assert!(access.figure_asset("file-1", 7, &id).is_none());
    }
}
