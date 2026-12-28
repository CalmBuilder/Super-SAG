use super::{
    control::{self, Control, Scope},
    library::{ManagedFile, SearchAccess, SourceRevision},
};
use crate::{
    sag_mcp::{Output, SagTools},
    store,
};
use anyhow::Result;
use sag_protocol::types::Candidate;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub(crate) struct TenantTools {
    pub tools: SagTools,
    control: Arc<Control>,
    scope: Scope,
    access: Arc<SearchAccess>,
    observed: Arc<Mutex<HashMap<String, SourceRevision>>>,
}

impl TenantTools {
    pub(crate) fn new(
        tools: SagTools,
        control: Arc<Control>,
        scope: Scope,
        access: Arc<SearchAccess>,
    ) -> Self {
        Self {
            tools,
            control,
            scope,
            access,
            observed: Arc::default(),
        }
    }

    pub(crate) fn sources(&self) -> Result<Vec<SourceRevision>> {
        Ok(self
            .observed
            .lock()
            .map_err(|_| control::stale())?
            .values()
            .cloned()
            .collect())
    }

    fn file_at(&self, path: &str) -> Result<&ManagedFile> {
        let original = self.access.documents.get(path).map_or(path, String::as_str);
        self.access.files.get(original).ok_or_else(control::missing)
    }

    fn remember<'a>(&self, files: impl IntoIterator<Item = &'a str>) -> Result<()> {
        let mut revisions = Vec::new();
        let mut seen = HashSet::new();
        for path in files {
            let file = self.file_at(path)?;
            if !seen.insert(&file.id) {
                continue;
            }
            if crate::docling::fingerprint(&file.path)? != file.sha256 {
                return Err(control::stale());
            }
            revisions.push(SourceRevision {
                shared: self.access.proof(&file.id),
                file_id: file.id.clone(),
                revision: file.revision,
                sha256: file.sha256.clone(),
                indexed_sha256: self
                    .access
                    .document_hashes
                    .get(&file.id)
                    .ok_or_else(control::stale)?
                    .clone(),
            });
        }
        let mut observed = self.observed.lock().map_err(|_| control::stale())?;
        for revision in revisions {
            observed.insert(revision.file_id.clone(), revision);
        }
        Ok(())
    }

    pub(crate) async fn call(&self, name: &str, arguments: Value) -> Result<Output> {
        if self.access.shared.is_empty() && name == "read" && arguments.get("aggregate").is_some() {
            self.access.check(&self.control, &self.scope)?;
        }
        if self.access.shared.is_empty() || !matches!(name, "list" | "grep" | "read" | "search") {
            return self.one(name, arguments, self.tools.clone()).await;
        }
        self.access.check(&self.control, &self.scope)?;
        let requested = arguments.get("path").and_then(Value::as_str);
        let mut result: Option<Output> = None;
        let groups = self.access.by_store();
        let page_field = match name {
            "grep" => Some(("matches", crate::sag_mcp::matches_size())),
            "list" => Some(("items", crate::sag_mcp::page_size())),
            _ => None,
        }
        .filter(|_| groups.len() > 1 && requested.is_none());
        let start = arguments.get("offset").and_then(Value::as_u64).unwrap_or(0);
        let mut skip = start;
        let mut remaining = arguments
            .get("length")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| page_field.map_or(0, |(_, size)| size as u64));
        if page_field.is_some() && remaining == 0 {
            return Err(control::invalid());
        }
        // Each owner's existing index runs the same tool. No pooled index, new scoring,
        // or access to the source department's model configuration or credentials.
        for docs in groups.into_values() {
            if requested.is_some_and(|id| {
                !docs
                    .iter()
                    .any(|p| self.file_at(p).is_ok_and(|f| f.id == id))
            }) {
                continue;
            }
            let mut tools = self.tools.clone();
            if let Some(service) = self.access.store_for(&docs[0]) {
                tools.store = service.store.clone();
            }
            tools.references.retain(|p| docs.contains(p));
            tools.scope = docs;
            let mut args = arguments.clone();
            if let Some((field, _)) = page_field {
                // Offset is global to this call. Find its position by consuming the
                // earlier source's own pages, never by skipping it in every store.
                let mut cursor = 0;
                while skip > 0 {
                    args["offset"] = json!(cursor);
                    args["length"] = json!(skip);
                    let probe = self.one(name, args.clone(), tools.clone()).await?;
                    let n = probe.data[field]
                        .as_array()
                        .ok_or_else(control::stale)?
                        .len() as u64;
                    cursor += n;
                    skip = skip.saturating_sub(n);
                    if n == 0 || probe.data["has_more"] != true {
                        break;
                    }
                }
                args["offset"] = json!(cursor);
                args["length"] = json!(remaining.max(1));
            }
            let mut part = self.one(name, args, tools).await?;
            if let Some((field, _)) = page_field {
                let n = part.data[field]
                    .as_array()
                    .ok_or_else(control::stale)?
                    .len() as u64;
                if let Some(previous) = result.as_mut() {
                    let over_limit = name == "grep"
                        && previous.data["returned_characters"].as_u64().unwrap_or(0)
                            + part.data["returned_characters"].as_u64().unwrap_or(0)
                            > previous.data["character_limit"]
                                .as_u64()
                                .unwrap_or(u64::MAX);
                    if n > 0 && (remaining == 0 || over_limit) {
                        previous.data["has_more"] = json!(true);
                        if name == "grep" {
                            previous.data["truncated"] = json!(true);
                        }
                        break;
                    }
                }
                remaining = remaining.saturating_sub(n);
                part.data["offset"] = json!(start);
            }
            if let Some(previous) = result.as_mut() {
                merge(previous, part, name)?;
            } else {
                result = Some(part);
            }
            if result.as_ref().is_some_and(|r| r.data["has_more"] == true) {
                break;
            }
        }
        if let (Some((field, _)), Some(out)) = (page_field, result.as_mut()) {
            let n = out.data[field].as_array().ok_or_else(control::stale)?.len() as u64;
            out.data["next_offset"] =
                json!((out.data["has_more"] == true).then_some(start.saturating_add(n)));
        }
        self.access.check(&self.control, &self.scope)?;
        result.ok_or_else(control::missing)
    }

    async fn one(&self, name: &str, mut arguments: Value, mut tools: SagTools) -> Result<Output> {
        if name == "list" {
            tools.scope = tools
                .scope
                .iter()
                .filter_map(|p| self.access.documents.get(p).cloned())
                .collect();
            tools.scope.sort();
        }
        if let Some(id) = arguments.get("path").and_then(Value::as_str) {
            let (indexed, original) = self
                .access
                .documents
                .iter()
                .find(|(_, original)| {
                    self.access
                        .files
                        .get(original.as_str())
                        .is_some_and(|file| file.id == id)
                })
                .ok_or_else(control::missing)?;
            arguments["path"] = json!(if name == "list" { original } else { indexed });
        }
        let check = |candidates: &[Candidate], evidence: &[Candidate]| {
            self.remember(candidates.iter().chain(evidence).map(|c| c.path.as_str()))?;
            self.access.check(&self.control, &self.scope)
        };
        let statistics = name == "read"
            && (arguments.get("aggregate").is_some() || arguments.get("group_by").is_some());
        let requested = arguments.get("path").and_then(Value::as_str).map(str::to_owned);
        let outcome = tools.execute_authorized(name, arguments, &check).await;
        if statistics && outcome.is_err() {
            // Keep the existing access error classification if revalidation fails.
            let path = requested.as_deref().ok_or_else(control::missing)?;
            self.remember([path].into_iter())?;
            self.access.check(&self.control, &self.scope)?;
        }
        let mut output = outcome?;
        let mut paths = Vec::new();
        self.replace_paths(&mut output.data, &mut paths)?;
        self.remember(paths.iter().map(String::as_str))?;
        for candidate in &mut output.sources {
            let file = self.file_at(&candidate.path)?;
            let original = store::path_text(&file.path)?;
            candidate.source_path = self.access.shared.is_empty().then_some(original);
            candidate.path = file.id.clone();
            candidate.title = file.name.clone();
        }
        self.access.check(&self.control, &self.scope)?;
        Ok(output)
    }

    fn replace_paths(&self, value: &mut Value, paths: &mut Vec<String>) -> Result<()> {
        match value {
            Value::Array(items) => {
                for item in items {
                    self.replace_paths(item, paths)?;
                }
            }
            Value::Object(fields) => {
                if let Some(raw) = fields.get("path").and_then(Value::as_str) {
                    let file = self.file_at(raw)?;
                    paths.push(raw.to_owned());
                    fields.insert("name".into(), json!(file.name));
                    fields.insert("path".into(), json!(file.id));
                }
                for (key, item) in fields.iter_mut() {
                    if key != "path" {
                        self.replace_paths(item, paths)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

// Preserve the original ordering within each source and adjust only the indices
// that address the combined evidence array.
fn merge(out: &mut Output, mut part: Output, name: &str) -> Result<()> {
    let field = match name {
        "list" => "items",
        "grep" => "matches",
        "search" => "locations",
        _ => return Err(control::invalid()),
    };
    let mut rows = part.data[field]
        .take()
        .as_array()
        .cloned()
        .ok_or_else(control::stale)?;
    for row in &mut rows {
        if let Some(i) = row.get("source_index").and_then(Value::as_u64) {
            row["source_index"] = json!(i + out.sources.len() as u64);
        }
    }
    out.data[field]
        .as_array_mut()
        .ok_or_else(control::stale)?
        .extend(rows);
    if let Some(instruction) = part.data.get("table_citation_instruction") {
        out.data["table_citation_instruction"] = instruction.clone();
    }
    if name != "search" {
        if part.data["has_more"] == true {
            out.data["has_more"] = json!(true);
        }
        if out.data["has_more"] == true {
            out.data["next_offset"] = json!(
                out.data["offset"].as_u64().unwrap_or(0)
                    + out.data[field].as_array().unwrap().len() as u64
            );
        }
        if name == "grep" {
            out.data["returned_characters"] = json!(
                out.data["returned_characters"].as_u64().unwrap_or(0)
                    + part.data["returned_characters"].as_u64().unwrap_or(0)
            );
            if part.data["truncated"] == true {
                out.data["truncated"] = json!(true);
            }
        }
    }
    out.sources.extend(part.sources);
    out.trace.extend(part.trace);
    Ok(())
}
