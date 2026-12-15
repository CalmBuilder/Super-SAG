use super::{control, guarded, CancellationToken, Http, Scope};
use crate::service::{self, EventSink, Service};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use sag_protocol::{
    types::{ConversionStorage, NoteSettings, ReasoningEffort, Settings},
    EventEnvelope, Operation, Output, ServiceEvent,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MemberPreferences {
    theme: String,
    language: Option<String>,
    editor_size: usize,
    editor_open_mode: Option<String>,
    #[serde(default)]
    model_profiles: BTreeMap<String, MemberModelProfile>,
    notes: Option<NoteSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    show_answer_sources: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MemberModelProfile {
    reasoning_effort: Option<ReasoningEffort>,
}

pub(super) fn preferences(http: &Http, caller: &Scope) -> Result<Option<MemberPreferences>> {
    http.control.read_scoped(caller, |db, scope| {
        let value: Option<String> = db
            .query_row(
                "SELECT value FROM member_preferences WHERE tenant_id=? AND member_id=?",
                params![scope.tenant_id, scope.member_id],
                |row| row.get(0),
            )
            .optional()?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    })
}

pub(super) fn save_preferences(
    http: &Http,
    caller: &Scope,
    preferences: MemberPreferences,
    id: &str,
) -> Result<Value> {
    if preferences.theme.len() > 100
        || preferences.language.as_ref().is_some_and(|s| s.len() > 32)
        || !(10..=64).contains(&preferences.editor_size)
        || preferences.model_profiles.len() > 256
        || preferences
            .model_profiles
            .keys()
            .any(|name| name.len() > 512)
        || preferences
            .notes
            .as_ref()
            .and_then(|notes| notes.folder.as_ref())
            .is_some_and(|path| path.len() > 4096)
        || preferences
            .editor_open_mode
            .as_deref()
            .is_some_and(|mode| !matches!(mode, "view" | "edit"))
    {
        return Err(control::invalid());
    }
    let value = serde_json::to_string(&preferences)?;
    http.control.write_scoped(caller, |db, scope| {
        db.execute(
            "INSERT INTO member_preferences(tenant_id,member_id,value) VALUES(?,?,?)
            ON CONFLICT(tenant_id,member_id) DO UPDATE SET value=excluded.value",
            params![scope.tenant_id, scope.member_id, value],
        )?;
        Ok(())
    })?;
    let tenant = http.library.service(&http.control, caller)?;
    settings_changed(&tenant, id);
    Ok(Value::Null)
}

fn version(settings: &Settings) -> Result<String> {
    Ok(crate::store::hash(&serde_json::to_vec(settings)?))
}

pub(super) fn view(tenant: &Arc<Service>) -> Result<Value> {
    let mut settings = service::get_settings(tenant).map_err(anyhow::Error::msg)?;
    let revision = version(&settings)?;
    settings.credential_error = None;
    settings.model_proxy.password = None;
    settings.chat_import_folder = None;
    settings.notes.folder = None;
    settings.mcp_servers.clear();
    for profile in settings.model_profiles.values_mut() {
        profile.mcp_servers.clear();
        profile
            .mcp_tools
            .retain(|name, _| name == crate::sag_mcp::ID);
    }
    if matches!(
        settings.conversion_storage,
        ConversionStorage::Custom { .. }
    ) {
        settings.conversion_storage = ConversionStorage::Custom {
            directory: String::new(),
        };
    }
    let mut public = serde_json::to_value(settings)?;
    public["tenant_config_revision"] = json!(revision);
    Ok(public)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Section {
    Models,
    Answer,
    Retrieval,
    Files,
    Network,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveSettings {
    #[serde(default)]
    section: Option<Section>,
    #[serde(default)]
    sections: Vec<Section>,
    revision: String,
    settings: Settings,
    #[serde(default)]
    answer_key: String,
    #[serde(default)]
    jev_key: String,
    #[serde(default)]
    mineru_key: String,
}

fn sink(tenant: &Arc<Service>, caller: &Scope, id: &str, cancel: CancellationToken) -> EventSink {
    EventSink {
        owner: format!("web:{}", caller.member_id),
        request_id: Some(id.into()),
        cancel,
        bus: tenant.events.clone(),
    }
}

pub(super) fn settings_changed(tenant: &Arc<Service>, request: &str) {
    let _ = tenant.events.send((
        None,
        EventEnvelope {
            request_id: Some(request.into()),
            event: ServiceEvent::SettingsChanged,
        },
    ));
}

pub(super) fn save(http: &Http, caller: &Scope, input: SaveSettings, id: &str) -> Result<Value> {
    let mut sections = input.sections;
    sections.extend(input.section);
    if sections.is_empty() {
        return Err(control::invalid());
    }
    let tenant = http.library.service(&http.control, caller)?;
    http.library
        .configure(&http.control, caller, id, "tenant_settings_updated", || {
            let current = service::get_settings(&tenant).map_err(anyhow::Error::msg)?;
            if version(&current)? != input.revision {
                return Err(control::Rejected(
                    409,
                    "settings_changed",
                    "租户设置已更新，请重新打开设置",
                )
                .into());
            }
            let mut settings = current;
            let incoming = input.settings;
            let mut answer_key = String::new();
            let mut jev_key = String::new();
            let mut mineru_key = String::new();
            for section in sections {
            match section {
                Section::Models => {
                    settings.answer = incoming.answer.clone();
                    settings.jev = incoming.jev.clone();
                    answer_key = input.answer_key.clone();
                    jev_key = input.jev_key.clone();
                }
                Section::Answer => {
                    settings.answer_context_tokens = incoming.answer_context_tokens;
                    settings.answer_output_tokens = incoming.answer_output_tokens;
                    settings.max_tool_calls = incoming.max_tool_calls;
                    settings.timeout_secs = incoming.timeout_secs;
                    let mut profiles = incoming.model_profiles.clone();
                    for (name, profile) in &mut profiles {
                        profile.reasoning_effort = settings.model_profiles.get(name)
                            .and_then(|previous| previous.reasoning_effort);
                    }
                    settings.model_profiles = profiles;
                }
                Section::Retrieval => {
                    settings.retrieval = incoming.retrieval.clone();
                    settings.runtime = incoming.runtime.clone();
                    settings.search_summary_enabled = incoming.search_summary_enabled;
                    settings.search_summary_model = incoming.search_summary_model.clone();
                    settings.search_summary_sources = incoming.search_summary_sources;
                }
                Section::Files => {
                    if !incoming.mineru.provider.hosted() {
                        return Err(control::denied());
                    }
                    settings.document_parser = incoming.document_parser;
                    settings.document_parser_model = incoming.document_parser_model.clone();
                    settings.document_parser_pdf_prompt = incoming.document_parser_pdf_prompt.clone();
                    settings.document_parser_image_prompt = incoming.document_parser_image_prompt.clone();
                    settings.photo_vision = incoming.photo_vision;
                    settings.convert_other_formats = incoming.convert_other_formats;
                    settings.conversion_formats = incoming.conversion_formats.clone();
                    if !matches!(&incoming.conversion_storage, ConversionStorage::Custom { directory } if directory.is_empty()) {
                        settings.conversion_storage = incoming.conversion_storage.clone();
                    }
                    settings.file_types = incoming.file_types.clone();
                    settings.excluded = incoming.excluded.clone();
                    settings.watch = incoming.watch;
                    settings.show_hidden = incoming.show_hidden;
                    settings.show_index_details = incoming.show_index_details;
                    settings.index_hidden_excel_rows = incoming.index_hidden_excel_rows;
                    settings.mineru = incoming.mineru.clone();
                    settings.runtime = incoming.runtime.clone();
                    settings.index_workers = incoming.index_workers;
                    settings.conversion_workers = incoming.conversion_workers;
                    settings.local_ocr = incoming.local_ocr;
                    mineru_key = input.mineru_key.clone();
                }
                Section::Network => settings.model_proxy = incoming.model_proxy.clone(),
            }
            }
            service::save_settings(
                settings,
                answer_key,
                jev_key,
                mineru_key,
                None,
                &tenant,
                &sink(&tenant, caller, id, CancellationToken::new()),
            )
            .map_err(anyhow::Error::msg)
        })?;
    settings_changed(&tenant, id);
    http.control.read_scoped(caller, |_, _| view(&tenant))
}

pub(super) async fn operation(
    http: &Http,
    caller: &Scope,
    operation: Operation,
    id: &str,
    disconnected: &CancellationToken,
) -> Result<Value> {
    let tenant = http.library.service(&http.control, caller)?;
    if matches!(&operation, Operation::GetAccess) {
        http.control.read_scoped(caller, |_, _| Ok(()))?;
        return Ok(json!(tenant.cli.access()));
    }
    if matches!(&operation, Operation::DoclingStatus) {
        http.control.read_scoped(caller, |_, _| Ok(()))?;
        let mut status = tenant.store.docling.status();
        // Component errors may contain deployment-host paths.
        status.message.clear();
        status.error = status.error.map(|_| "组件状态异常，请联系服务器部署者".into());
        return Ok(json!(status));
    }
    if !http.library.can_configure(&http.control, caller)? {
        return Err(control::denied());
    }
    match &operation {
        Operation::SetAccess { access } => {
            http.library.configure(&http.control, caller, id, "tenant_cli_access_updated", || {
                tenant.cli.configure(access.clone())
            })?;
            settings_changed(&tenant, id);
            return Ok(Value::Null);
        }
        Operation::SetConversionWorkers { workers } => {
            http.library.configure(&http.control, caller, id, "tenant_conversion_workers_updated", || {
                let mut settings = tenant.store.settings()?;
                settings.conversion_workers = *workers;
                tenant.store.save_settings(&settings)?;
                Ok(())
            })?;
            settings_changed(&tenant, id);
            return Ok(Value::Null);
        }
        Operation::ClearModelKey { kind } if matches!(kind.as_str(), "answer" | "jev") => {
            http.library.configure(
                &http.control,
                caller,
                id,
                "tenant_model_credential_removed",
                || service::clear_model_key(kind.clone(), &tenant).map_err(anyhow::Error::msg),
            )?;
            settings_changed(&tenant, id);
            return Ok(Value::Null);
        }
        Operation::ClearMineruKey { config } => {
            http.library.configure(
                &http.control,
                caller,
                id,
                "tenant_parser_credential_removed",
                || crate::mineru::clear_key(&tenant.data_dir, config),
            )?;
            settings_changed(&tenant, id);
            return Ok(Value::Null);
        }
        Operation::ReindexAll
        | Operation::RetryFailedIndexes
        | Operation::SetIndexPaused { .. }
        | Operation::ClearIndexHistory => {
            http.library
                .configure(&http.control, caller, id, "tenant_index_updated", || {
                    match &operation {
                        Operation::ReindexAll => {
                            service::reindex_all(&tenant).map_err(anyhow::Error::msg)?;
                        }
                        Operation::RetryFailedIndexes => {
                            service::retry_failed_indexes(&tenant).map_err(anyhow::Error::msg)?;
                        }
                        Operation::SetIndexPaused { paused } => {
                            tenant.store.indexing.set_paused(*paused);
                        }
                        Operation::ClearIndexHistory => tenant.store.clear_index_history()?,
                        _ => unreachable!(),
                    }
                    Ok(())
                })?;
            let _ = tenant.events.send((
                None,
                EventEnvelope {
                    request_id: Some(id.into()),
                    event: ServiceEvent::DataChanged,
                },
            ));
            return Ok(Value::Null);
        }
        Operation::TestMineru { config, .. } if !config.provider.hosted() => {
            return Err(control::denied());
        }
        Operation::TestModel { .. }
        | Operation::ListAnswerModels { .. }
        | Operation::TestProxyConnection { .. }
        | Operation::TestMineru { .. }
        | Operation::DoclingStatus
        | Operation::RuntimeSchema
        | Operation::MineruSchema => {}
        _ => return Err(control::denied()),
    }
    let cancel = disconnected.child_token();
    let _guard = cancel.clone().drop_guard();
    let sink = sink(&tenant, caller, id, cancel.clone());
    let result = guarded(http, caller, disconnected, &cancel, async {
        tenant
            .handle(operation, &sink)
            .await
            .map_err(anyhow::Error::msg)
    })
    .await?;
    Ok(match result {
        Output::Text(text) => json!(text),
        Output::Strings(items) => json!(items),
        Output::Docling(state) => json!(state),
        _ => return Err(control::invalid()),
    })
}
