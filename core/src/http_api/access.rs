//! Key-specific grants, separate from the store's global knowledge-base authorization.
use super::{directory, scopes, ApiError, Store};
use anyhow::{bail, Result};
use hyper::StatusCode;
use sag_protocol::ApiScope;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, sync::Arc};
use crate::enterprise::{control::{Control, Scope}, library::SearchAccess};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum KeyScope {
    #[default]
    All,
    Folders {
        directories: Vec<DirectoryGrant>,
    },
    #[serde(skip)]
    Enterprise { state: Arc<EnterpriseAccess> },
}

pub(super) struct EnterpriseAccess {
    control: Arc<Control>,
    caller: Scope,
    access: SearchAccess,
    cli: Option<(Arc<crate::cli_service::CliService>, u64)>,
}

impl EnterpriseAccess {
    fn cli_current(&self) -> bool {
        self.cli.as_ref().is_none_or(|(cli, version)| {
            cli.access_version() == *version && cli.access().enabled && cli.access_version() == *version
        })
    }

    fn current(&self) -> std::result::Result<(), ApiError> {
        if !self.cli_current() { return Err(ApiError::unauthorized()); }
        self.control.read_scoped(&self.caller, |_,_| Ok(())).map_err(|_| ApiError::unauthorized())?;
        if !self.cli_current() { return Err(ApiError::unauthorized()); }
        Ok(())
    }

    fn roots(&self) -> Vec<String> {
        let mut paths = self.access.folders.keys().cloned().collect::<Vec<_>>();
        paths.sort();
        let mut roots: Vec<String> = Vec::new();
        for path in paths {
            if !roots.iter().any(|root| Path::new(&path).starts_with(root)) { roots.push(path); }
        }
        roots
    }

    fn check(&self, path: &Path) -> std::result::Result<(), ApiError> {
        self.current()?;
        self.check_path(path)
    }

    fn check_path(&self, path: &Path) -> std::result::Result<(), ApiError> {
        let value = crate::store::path_text(path).map_err(|_| forbidden())?;
        if self.access.folders.contains_key(&value) {
            return if path.canonicalize().ok().as_deref() == Some(path) { Ok(()) } else { Err(forbidden()) };
        }
        let original = self.access.documents.get(&value).map(String::as_str).unwrap_or(&value);
        let file = self.access.files.get(original).ok_or_else(forbidden)?;
        if file.path.canonicalize().ok().as_ref() != Some(&file.path)
            || !crate::docling::fingerprint(&file.path).is_ok_and(|hash| hash == file.sha256) {
            return Err(forbidden());
        }
        if value != original {
            let hash = self.access.document_hashes.get(&file.id).ok_or_else(forbidden)?;
            if !crate::docling::fingerprint(path).is_ok_and(|actual| &actual == hash) { return Err(forbidden()); }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct DirectoryGrant {
    path: String,
    canonical: String,
}

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "scope_unavailable",
        "授权文件夹已失效或发生变化，请在本机重新设置此 Key 的访问范围",
    )
}
fn forbidden() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "path_not_allowed",
        "目录不在此 Key 允许的知识库范围内",
    )
}

impl KeyScope {
    pub(super) fn enterprise(control: Arc<Control>, caller: Scope, access: SearchAccess) -> Self {
        Self::Enterprise { state: Arc::new(EnterpriseAccess { control, caller, access, cli:None }) }
    }

    pub(super) fn enterprise_cli(control: Arc<Control>, caller: Scope, access: SearchAccess,
        cli: Arc<crate::cli_service::CliService>) -> std::result::Result<Self, ApiError> {
        let version = cli.access_version();
        let result = Self::Enterprise { state: Arc::new(EnterpriseAccess { control, caller, access, cli:Some((cli, version)) }) };
        if !result.cli_current() { return Err(ApiError::unauthorized()); }
        Ok(result)
    }

    pub(super) fn cli_current(&self) -> bool {
        match self { Self::Enterprise { state } => state.cli_current(), _ => true }
    }

    /// Check the exact candidates again immediately before model scoring.
    pub(super) fn check_candidates(
        &self,
        candidates: &[crate::types::Candidate],
        evidence: &[crate::types::Candidate],
        selected: &HashSet<String>,
    ) -> std::result::Result<(), ApiError> {
        let Self::Enterprise { state } = self else { return Ok(()) };
        state.current()?;
        for candidate in candidates.iter().chain(evidence) {
            if !selected.contains(&candidate.path) { return Err(forbidden()); }
            let original = state.access.documents.get(&candidate.path).ok_or_else(forbidden)?;
            if candidate.source_path.as_ref().is_some_and(|source| source != original) { return Err(forbidden()); }
            let file = state.access.files.get(original).ok_or_else(forbidden)?;
            if state.access.document_hashes.get(&file.id) != Some(&candidate.hash) { return Err(forbidden()); }
            state.check(Path::new(&candidate.path))?;
        }
        state.current()
    }

    pub(super) fn relocate(&mut self, relocate: &impl Fn(&Path) -> Option<std::path::PathBuf>) -> Result<()> {
        if let Self::Folders { directories } = self {
            for grant in directories {
                if let Some(path) = relocate(Path::new(&grant.path)) {
                    grant.path = crate::store::path_text(&path)?;
                }
                if let Some(path) = relocate(Path::new(&grant.canonical)) {
                    grant.canonical = crate::store::path_text(&path)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn create(store: &Store, scope: ApiScope) -> Result<Self> {
        match scope {
            ApiScope::All => Ok(Self::All),
            ApiScope::Folders { paths } => {
                if paths.is_empty() {
                    bail!("请选择至少一个文件夹")
                }
                let paths =
                    scopes(store, &paths).map_err(|error| anyhow::anyhow!(error.message))?;
                let directories = paths
                    .into_iter()
                    .map(|path| {
                        let actual = Path::new(&path).canonicalize()?;
                        if crate::docling::in_output(&actual) {
                            bail!("请选择原始资料文件夹，不能授权转换结果目录")
                        }
                        Ok(DirectoryGrant {
                            path,
                            canonical: crate::store::path_text(&actual)?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(Self::Folders { directories })
            }
        }
    }

    pub(super) fn public(&self) -> ApiScope {
        match self {
            Self::All => ApiScope::All,
            Self::Folders { directories } => ApiScope::Folders {
                paths: directories.iter().map(|grant| grant.path.clone()).collect(),
            },
            Self::Enterprise { state } => ApiScope::Folders { paths: state.roots() },
        }
    }

    /// None is explicitly unrestricted; Some(empty) must never represent all.
    pub(super) fn validate(
        &self,
        store: &Store,
    ) -> std::result::Result<Option<Vec<String>>, ApiError> {
        if let Self::Enterprise { state } = self {
            state.current()?;
            return Ok(Some(state.roots()));
        }
        let Self::Folders { directories } = self else {
            return Ok(None);
        };
        if directories.is_empty() {
            return Err(unavailable());
        }
        let paths = directories
            .iter()
            .map(|grant| {
                let path = directory(store, &grant.path).map_err(|_| unavailable())?;
                let actual = path.canonicalize().map_err(|_| unavailable())?;
                if path != Path::new(&grant.path) || actual != Path::new(&grant.canonical) {
                    return Err(unavailable());
                }
                Ok(grant.path.clone())
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Some(paths))
    }

    pub(super) fn resolve(
        &self,
        store: &Store,
        requested: &[String],
    ) -> std::result::Result<Vec<String>, ApiError> {
        if let Self::Enterprise { state } = self {
            state.current()?;
            let mut paths = if requested.is_empty() { state.roots() } else { requested.to_vec() };
            for path in &paths {
                if !state.access.folders.contains_key(path) { return Err(forbidden()); }
                state.check(Path::new(path))?;
            }
            paths.sort();paths.dedup();
            let mut selected: Vec<String> = Vec::new();
            for path in paths {
                if !selected.iter().any(|root|Path::new(&path).starts_with(root)) { selected.push(path); }
            }
            return Ok(selected);
        }
        let Some(granted) = self.validate(store)? else {
            return scopes(store, requested);
        };
        if requested.is_empty() {
            return Ok(granted);
        }
        // Authorize the nearest existing ancestor before reporting existence/type
        // errors. Requests outside the grant always get the same denial, including
        // missing paths and in-scope symlinks leading into another project.
        for value in requested {
            let mut ancestor = Path::new(value);
            if !ancestor.is_absolute() {
                return Err(forbidden());
            }
            loop {
                match std::fs::symlink_metadata(ancestor) {
                    Ok(_) => break,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) =>
                    {
                        ancestor = ancestor.parent().ok_or_else(forbidden)?;
                    }
                    Err(_) => return Err(forbidden()),
                }
            }
            self.check_document(store, ancestor)?;
        }
        let selected = scopes(store, requested)?;
        if selected.iter().any(|path| {
            !granted
                .iter()
                .any(|grant| Path::new(path).starts_with(grant))
        }) {
            return Err(forbidden());
        }
        // Check actual targets as well as the index namespace (including historical roots).
        for path in &selected {
            self.check_document(store, Path::new(path))?;
        }
        Ok(selected)
    }

    /// Restricted requests use exact indexed file identities before retrieval.
    /// Legacy directory SQL normalizes backslashes for Windows and therefore
    /// cannot be a permission boundary for Unix filenames containing '\\'.
    pub(super) fn search_scope(
        &self,
        store: &Store,
        requested: &[String],
        exclude: &[String],
    ) -> std::result::Result<(Vec<String>, bool), ApiError> {
        if let Self::Enterprise { state } = self {
            let selected = self.resolve(store, requested)?;
            if selected.is_empty() { return Ok((Vec::new(),true)); }
            let excluded = if exclude.is_empty() { None } else {
                Some(store.search_scopes_excluding_each(&selected,exclude).map_err(ApiError::bad)?.into_iter().collect::<HashSet<_>>())
            };
            let mut files = Vec::new();
            for (document,original) in &state.access.documents {
                if !selected.iter().any(|folder|Path::new(original).starts_with(folder))
                    || excluded.as_ref().is_some_and(|allowed|!allowed.contains(document)) { continue; }
                // The scope snapshot already binds each document to a managed revision.
                // Verify its bytes once here and recheck the whole scope before returning.
                state.check_path(Path::new(document)).map_err(|_| unavailable())?;
                files.push(document.clone());
            }
            state.current()?;files.sort();files.dedup();
            return Ok((files,true));
        }
        let selected = self.resolve(store, requested)?;
        if matches!(self, Self::All) {
            return Ok((
                store
                    .search_scopes_excluding_each(&selected, exclude)
                    .map_err(ApiError::bad)?,
                !exclude.is_empty(),
            ));
        }
        let canonical_selected = selected
            .iter()
            .map(|path| Path::new(path).canonicalize())
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|_| unavailable())?;
        let mut files = Vec::new();
        for file in store.files().map_err(ApiError::internal)? {
            let source = Path::new(file.source_path.as_deref().unwrap_or(&file.path));
            // Prune unrelated metadata before filesystem/SQLite authorization.
            if !selected.iter().any(|path| source.starts_with(path))
                && !canonical_selected
                    .iter()
                    .any(|path| source.starts_with(path))
            {
                continue;
            }
            let Ok(indexed_source) = store.indexed_path(source) else {
                continue;
            };
            if !selected
                .iter()
                .any(|scope| indexed_source.starts_with(scope))
            {
                continue;
            }
            if self.check_document(store, source).is_err() {
                continue;
            }
            let output = Path::new(&file.path);
            // Do not let a stale indexed file become a directory or a different
            // symlink target while constructing the exact candidate set.
            if !output.is_file() || store.indexed_path(output).ok().as_deref() != Some(output) {
                continue;
            }
            files.push(file.path);
        }
        if !exclude.is_empty() {
            let allowed = store
                .search_scopes_excluding_each(&selected, exclude)
                .map_err(ApiError::bad)?
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            files.retain(|path| allowed.contains(path));
        }
        self.validate(store)?;
        files.sort();
        files.dedup();
        Ok((files, true))
    }

    // A cached rank or indexed pathname is never evidence of current permission.
    pub(super) fn allows_hit(
        &self, store: &Store, selected: &[String], path: &Path, source: Option<&Path>,
    ) -> bool {
        let original = source.unwrap_or(path);
        if !selected.iter().any(|dir| original.starts_with(dir))
            || !store.indexed_path(original).is_ok_and(|actual| actual == original)
            || self.check_document(store, original).is_err()
        {
            return false;
        }
        source.is_none() || (original.is_file() && path.is_file()
            && store.indexed_path(path).is_ok_and(|actual| actual == path)
            && store.conversion_source(path).is_ok_and(|current| current.as_deref() == Some(original)))
    }

    pub(super) fn check_document(
        &self,
        store: &Store,
        path: &Path,
    ) -> std::result::Result<(), ApiError> {
        if let Self::Enterprise { state } = self { return state.check(path); }
        let Self::Folders { directories } = self else {
            return Ok(());
        };
        let actual = store.authorize(path).map_err(|_| forbidden())?;
        if !directories
            .iter()
            .any(|grant| actual.starts_with(&grant.canonical))
        {
            return Err(forbidden());
        }
        Ok(())
    }

    pub(super) fn status_roots(&self, store: &Store) -> std::result::Result<Vec<Value>, ApiError> {
        let roots = store.roots().map_err(ApiError::internal)?;
        if let Self::Enterprise { state } = self {
            state.current()?;
            return state.roots().into_iter().map(|path| {
                let root = roots.iter().find(|root|Path::new(&path).starts_with(&root.path)).ok_or_else(unavailable)?;
                let count = state.access.documents.values().filter(|source|Path::new(source).starts_with(&path)).count();
                Ok(json!({"path":path,"status":root.status,"indexed_files":count}))
            }).collect();
        }
        let Some(granted) = self.validate(store)? else {
            return Ok(roots
                .into_iter()
                .map(|r| json!({"path":r.path,"status":r.status,"indexed_files":r.count}))
                .collect());
        };
        granted
            .into_iter()
            .map(|path| {
                let root = roots
                    .iter()
                    .find(|root| Path::new(&path).starts_with(&root.path))
                    .ok_or_else(unavailable)?;
                let count = store
                    .indexed_file_count(Path::new(&path))
                    .map_err(ApiError::internal)?;
                Ok(json!({"path":path,"status":root.status,"indexed_files":count}))
            })
            .collect()
    }

    pub(super) fn enterprise_folders(&self, path: Option<&str>, page: Option<(usize,usize)>) -> Option<std::result::Result<Value,ApiError>> {
        let Self::Enterprise { state } = self else { return None };
        Some((|| {
            state.current()?;
            let mut paths = if let Some(path) = path {
                if !state.access.folders.contains_key(path) { return Err(forbidden()); }
                state.check(Path::new(path))?;
                state.access.folders.keys().filter(|candidate|Path::new(candidate).parent()==Some(Path::new(path))).cloned().collect::<Vec<_>>()
            } else { state.roots() };
            paths.sort_by(|a,b|state.access.names.get(a).cmp(&state.access.names.get(b)).then(a.cmp(b)));
            let (limit,offset) = page.unwrap_or((usize::MAX,0));
            let has_more = paths.len().saturating_sub(offset) > limit;
            let folders = paths.into_iter().skip(offset).take(limit).map(|path| {
                json!({"name":state.access.names.get(&path).cloned().unwrap_or_default(),"path":path})
            }).collect::<Vec<_>>();
            state.current()?;
            Ok(if page.is_some() {json!({"next_offset":has_more.then_some(offset+folders.len()),"has_more":has_more,"offset":offset,"folders":folders})}
                else {json!({"folders":folders})})
        })())
    }

    pub(super) fn enterprise_walk_files(&self, selected: &[String]) -> Option<std::result::Result<Vec<String>,ApiError>> {
        let Self::Enterprise { state } = self else { return None };
        Some((|| {
            state.current()?;
            let mut files = Vec::new();
            let mut documents = std::collections::HashMap::<&str, Vec<&str>>::new();
            for (document, source) in &state.access.documents {
                documents.entry(source.as_str()).or_default().push(document.as_str());
            }
            for path in state.access.files.keys() {
                if selected.iter().any(|folder|Path::new(path).starts_with(folder)) {
                    state.check(Path::new(path))?;
                    if let Some(indexed) = documents.get(path.as_str()) {
                        for document in indexed { state.check(Path::new(document))?; }
                    }
                    files.push(path.clone());
                }
            }
            files.sort();files.dedup();Ok(files)
        })())
    }
}
