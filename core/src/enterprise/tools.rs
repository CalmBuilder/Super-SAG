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

pub(crate) const INDEXED_POSITION_GUIDANCE: &str = "line、spans 和 offset 指向索引正文。Excel 转换稿可能含新增表头分隔线或省略隐藏行，不能据此推算工作表原件的行号。引用 Excel 记录时，使用工作表、记录标识和原文引用；只有来源明确提供工作表原始行号时才写该行号。";
pub(crate) const TABLE_TOTAL_GUIDANCE: &str = "只按符合条件的实际数据记录计数，排除表头、分隔线和同一记录的重复片段。引用编号、片段数量和索引行号都不能当作记录数。资料不足时直接说明缺少的依据，不附加与问题无关的统计。汇总、计数或去重时，给参与结论的每条表格记录提供可点击引用。可以在分组结论后依次写出各记录的 cite_as，例如 [2][3][4]。请展开每个引用标记，范围写法只能点击首尾。只引用直接支撑回答的资料，不要为说明某份文件与问题无关而列出或引用它。证据不足以支持全量结论时，说明已经核实的范围。";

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

    pub(crate) async fn call(&self, name: &str, mut arguments: Value) -> Result<Output> {
        let mut tools = self.tools.clone();
        if name == "list" {
            tools.scope = self.access.documents.values().cloned().collect();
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
            self.control.read_scoped(&self.scope, |_, _| Ok(()))
        };
        let mut output = tools.execute_authorized(name, arguments, &check).await?;
        let mut paths = Vec::new();
        self.replace_paths(&mut output.data, &mut paths)?;
        self.remember(paths.iter().map(String::as_str))?;
        let mut has_converted_source = false;
        for candidate in &mut output.sources {
            let file = self.file_at(&candidate.path)?;
            let original = store::path_text(&file.path)?;
            has_converted_source |= candidate.path != original;
            candidate.source_path = Some(original);
            candidate.path = file.id.clone();
            candidate.title = file.name.clone();
        }
        if has_converted_source {
            output.data["source_positions"] = json!({
                "basis": "indexed_text",
                "explanation": INDEXED_POSITION_GUIDANCE,
            });
        }
        if let Some(Value::String(instruction)) = output.data.get_mut("table_citation_instruction") {
            instruction.push(' ');
            instruction.push_str(TABLE_TOTAL_GUIDANCE);
        }
        self.control.read_scoped(&self.scope, |_, _| Ok(()))?;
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
