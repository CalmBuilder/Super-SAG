pub(crate) mod delegated;
mod download;
use download::DownloadPolicy;
mod folder_access;
mod folder_rename;
mod share_preview;
pub(crate) mod shared;
pub(super) mod shares;
pub(crate) use shares::ShareChange;
use super::{
    control::{self, Control, Scope},
    mode,
};
use crate::{
    indexer::{self, IndexRequest},
    service::Service,
    store::{self, Store},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

// Compiled only into the explicitly requested acceptance-test binary.
#[cfg(feature = "test-fault-injection")]
pub(crate) fn test_file_publish_crash(point: &str) {
    if std::env::var("SAG_TEST_FILE_PUBLISH_CRASH").ok().as_deref() == Some(point) {
        #[cfg(unix)]
        unsafe { libc::raise(libc::SIGKILL); }
        #[cfg(not(unix))]
        std::process::abort();
    }
}

#[cfg(not(feature = "test-fault-injection"))]
pub(crate) fn test_file_publish_crash(_point: &str) {}

pub(crate) struct Library {
    services: Mutex<HashMap<String, Arc<Service>>>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            services: Mutex::new(HashMap::new()),
        }
    }
}

#[derive(Clone)]
struct Folder {
    id: String,
    parent_id: Option<String>,
    name: String,
    storage_name: String,
    custom: bool,
}

pub(super) struct Tree {
    folders: HashMap<String, Folder>,
    explicit: HashMap<String, i64>,
}

struct FolderActionPlan {
    folder: String,
    path: PathBuf,
    root: String,
    identity: String,
    action: &'static str,
    audit_action: &'static str,
    old_rules: Option<String>,
    new_rules: Option<String>,
}

struct CliRegistrationPlan {
    path: PathBuf,
    root: String,
    identity: String,
    top_level: bool,
    old_rules: Option<String>,
    new_rules: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct FolderView {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub level: i64,
    can_download_original: bool,
    custom: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FolderCreation {
    pub(crate) operation_id: Uuid,
    pub(crate) parent_id: Option<String>,
    pub(crate) name: String,
    pub(crate) manager_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    member_id: Option<String>,
    level: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Permissions {
    folder_id: String,
    #[serde(default, deserialize_with = "control::supplied_version")]
    acl_version: Option<i64>,
    custom: bool,
    grants: Vec<Grant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rename {
    folder_id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyCreate {
    name: String,
    folders: Vec<String>,
    expires_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyUpdate {
    id: String,
    folders: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyRevoke { id: String }

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Upload {
    pub folder_id: String,
    pub name: String,
    pub operation_id: Uuid,
    pub replace: Option<Replacement>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Replacement {
    pub(crate) file_id: String,
    pub(crate) revision: i64,
}

#[derive(Clone)]
pub(crate) struct ManagedFile {
    pub id: String,
    pub folder_id: String,
    pub name: String,
    pub path: PathBuf,
    pub sha256: String,
    pub revision: i64,
}

#[derive(Serialize)]
pub(crate) struct FileView {
    pub(crate) id: String,
    pub(crate) folder_id: String,
    pub(crate) name: String,
    pub(crate) revision: i64,
    pub(crate) indexed: bool,
}

#[derive(Serialize)]
pub(crate) struct RemovedFolderView {
    id: String,
    path: String,
}

#[derive(Clone, Default)]
pub(crate) struct SearchAccess {
    pub shared: HashMap<String,shared::Remote>,
    // Applies to visible originals only. Never filter indexed documents by this set.
    pub(crate) restricted_folders: HashSet<String>,
    pub names: HashMap<String, String>,
    pub files: HashMap<String, ManagedFile>,
    pub folders: HashMap<String, String>,
    pub indexed: Vec<String>,
    pub documents: HashMap<String, String>,
    pub document_hashes: HashMap<String, String>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct SourceRevision {
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub shared: Option<shared::Binding>,
    pub file_id: String,
    pub revision: i64,
    pub sha256: String,
    #[serde(default)]
    pub indexed_sha256: String,
}

#[derive(Clone)]
struct NoteDependencies {
    revision: i64,
    sources: Vec<SourceRevision>,
}

fn note_dependencies(store: &Store) -> Result<HashMap<String, NoteDependencies>> {
    let connection = store.connection();
    let mut query = connection.prepare("SELECT file_id,revision,sources FROM enterprise_note_dependencies")?;
    let rows = query.query_map([], |row| Ok((row.get::<_,String>(0)?,row.get::<_,i64>(1)?,row.get::<_,String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(|(id,revision,sources)| Ok((id,NoteDependencies {
        revision, sources:serde_json::from_str(&sources)?,
    }))).collect()
}

fn note_visible(
    id: &str,
    files: &HashMap<String, ManagedFile>,
    dependencies: &HashMap<String, NoteDependencies>,
    store: &Store,
    visiting: &mut HashSet<String>,
    cache: &mut HashMap<String, bool>,
) -> Result<bool> {
    if let Some(result) = cache.get(id) { return Ok(*result); }
    let Some(file) = files.get(id) else { return Ok(false); };
    let Some(note) = dependencies.get(id) else { return Ok(true); };
    if note.revision != file.revision || !checksum(&file.path).is_ok_and(|hash| hash == file.sha256)
        || !visiting.insert(id.to_owned()) { return Ok(false); }
    let mut visible = true;
    for source in &note.sources {
        let Some(original) = files.get(&source.file_id) else { visible = false; break; };
        let indexed = indexed_document(store, original)?;
        let valid_index = indexed.as_ref().is_some_and(|(path, hash)|
            checksum(Path::new(path)).is_ok_and(|actual| actual == *hash));
        let original_version = original.revision == source.revision
            && original.sha256 == source.sha256
            && indexed.as_ref().is_some_and(|(_, hash)| hash == &source.indexed_sha256);
        let newer_version = original.revision > source.revision;
        if !(original_version || newer_version)
            || !checksum(&original.path).is_ok_and(|hash| hash == original.sha256)
            || !valid_index
            || !note_visible(&source.file_id, files, dependencies, store, visiting, cache)? {
            visible = false;
            break;
        }
    }
    visiting.remove(id);
    cache.insert(id.to_owned(), visible);
    Ok(visible)
}

#[derive(Clone)]
pub(crate) struct StoredChat {
    pub conversation: sag_protocol::types::Conversation,
    pub sources: Vec<Vec<SourceRevision>>,
    pub version: Option<i64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuestionDraft {
    pub question: String,
    #[serde(default)]
    pub images: Vec<String>,
}

impl StoredChat {
    pub(crate) fn new(question: &str) -> Self {
        Self {
            conversation: sag_protocol::types::Conversation {
                id: control::id(),
                title: question.chars().take(48).collect(),
                updated: store::now(),
                deleted: false,
                messages: Vec::new(),
            },
            sources: Vec::new(),
            version: None,
        }
    }
}

#[derive(PartialEq)]
pub(crate) struct FigureAsset {
    pub path: PathBuf,
    // Bind a linked original to its file ID, revision and bytes across the async read.
    original: Option<(String, i64, String)>,
}

impl SearchAccess {
    /// Resolve a figure using only currently visible managed resources. No client path is trusted.
    pub(crate) fn figure_asset(&self, source_id: &str, revision: i64, id: &str) -> Option<FigureAsset> {
        if self.shared.contains_key(source_id) || id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) { return None; }
        let source = self.files.values().find(|file| file.id == source_id && file.revision == revision)?;
        let original = store::path_text(&source.path).ok()?;
        if !self.document_hashes.contains_key(source_id) { return None; }
        for (document, owner) in &self.documents {
            if owner == &original && document != &original {
                if let Some(figure) = crate::figures::manifest_figure(Path::new(document), id).ok().flatten() {
                    return Some(FigureAsset { path: PathBuf::from(figure.path), original: None });
                }
            }
        }
        // Linked Markdown images must themselves be visible managed files.
        self.files.iter().find_map(|(path, file)| {
            if self.shared.contains_key(&file.id) || crate::figures::asset_extension(&file.path).is_none()
                || self.restricted_folders.contains(&file.folder_id)
                || &store::hash(path.as_bytes())[..16] != id
                || checksum(&file.path).ok().as_deref() != Some(file.sha256.as_str()) {
                return None;
            }
            Some(FigureAsset {
                path: file.path.canonicalize().ok()?,
                original: Some((file.id.clone(), file.revision, file.sha256.clone())),
            })
        })
    }

    pub(crate) fn restrict(&mut self, resources: &[String]) -> Result<()> {
        if resources.is_empty() {
            self.local_only();
            return Ok(());
        }
        let paths: Vec<_> = resources
            .iter()
            .map(|id| {
                self.folders.iter().find(|(_, folder)| *folder == id).map(|(path, _)| path)
                    .or_else(|| self.files.iter().find(|(_, file)| &file.id == id).map(|(path, _)| path))
                    .cloned().ok_or_else(control::missing)
            })
            .collect::<Result<_>>()?;
        let includes = |path: &str| paths.iter().any(|root| Path::new(path).starts_with(root));
        self.names.retain(|path, _| includes(path));
        self.folders.retain(|path, _| includes(path));
        self.files.retain(|path, _| includes(path));
        self.documents.retain(|_, original| includes(original));
        self.indexed.retain(|path| self.documents.contains_key(path));
        self.shared.retain(|id,_| resources.contains(id));
        self.document_hashes.retain(|id, _| self.files.values().any(|file| &file.id == id));
        Ok(())
    }

    pub(crate) fn has_source(&self, source: &SourceRevision) -> bool {
        if self.proof(&source.file_id)!=source.shared {return false;}
        self.files.values().any(|file| {
            file.id == source.file_id
                && file.revision == source.revision
                && file.sha256 == source.sha256
                && self.document_hashes.get(&file.id) == Some(&source.indexed_sha256)
                && checksum(&file.path).is_ok_and(|hash| hash == source.sha256)
        })
    }

    /// A note can be reviewed after a source edit when the same managed file,
    /// its current bytes, and its current index still pass authorization and integrity checks.
    pub(crate) fn has_current_source(&self, source: &SourceRevision) -> bool {
        if source.shared.is_some() {return false;}
        self.files.values().any(|file| {
            if file.id != source.file_id || file.revision < source.revision
                || !checksum(&file.path).is_ok_and(|hash| hash == file.sha256) { return false; }
            let Some(hash) = self.document_hashes.get(&file.id) else { return false; };
            if file.revision == source.revision && (file.sha256 != source.sha256 || hash != &source.indexed_sha256) { return false; }
            let Ok(path) = store::path_text(&file.path) else { return false; };
            self.documents.iter().any(|(document, original)| original == &path
                && checksum(Path::new(document)).is_ok_and(|actual| actual == *hash))
        })
    }
}

fn managed_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ManagedFile> {
    Ok(ManagedFile {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        name: row.get(2)?,
        path: row.get::<_, String>(3)?.into(),
        sha256: row.get(4)?,
        revision: row.get(5)?,
    })
}

fn file(db: &Connection, id: &str) -> Result<ManagedFile> {
    db.query_row("SELECT id,folder_id,name,path,sha256,revision FROM managed_files WHERE id=? AND state='active'",
        [id],managed_row).optional()?.ok_or_else(control::missing)
}

fn validate_file(tree: &Tree, root: &Path, file: &ManagedFile, level: i64) -> Result<()> {
    tree.permit(&file.folder_id, level)?;
    let folder = tree.path(root, &file.folder_id)?;
    validate_file_location(&folder, file)
}

fn validate_file_location(folder: &Path, file: &ManagedFile) -> Result<()> {
    if file.path != folder.join(component(&file.name)?)
        || !file
            .path
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file())
        || file.path.canonicalize().ok().as_ref() != Some(&file.path)
    {
        return Err(control::missing());
    }
    Ok(())
}

pub(crate) fn checksum(path: &Path) -> Result<String> {
    crate::docling::fingerprint(path)
}

fn unchanged_prepositioned(path: &Path, expected: &fs::Metadata) -> Result<()> {
    let actual = path.symlink_metadata()?;
    ensure!(actual.is_file() && path.canonicalize()? == path && expected.len() == actual.len()
        && expected.modified()? == actual.modified()?, "文件已更改，请重试");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(expected.dev() == actual.dev() && expected.ino() == actual.ino(), "文件已更改，请重试");
    }
    Ok(())
}

fn prepositioned_tree(root: &Path) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut directories = Vec::new();
    let mut files = Vec::new();
    let entries = walkdir::WalkDir::new(root).follow_links(false).into_iter().filter_entry(|entry| {
        entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
    });
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let name = path.file_name().and_then(|name| name.to_str()).ok_or_else(control::invalid)?;
        if component(name)? != name { return Err(control::invalid()); }
        if entry.file_type().is_symlink() { return Err(control::conflict()); }
        if entry.file_type().is_dir() {
            checked_directory(path)?;
            directories.push(path.to_owned());
        } else if entry.file_type().is_file() {
            files.push(path.to_owned());
        } else {
            return Err(control::invalid());
        }
    }
    directories.sort_by(|a,b| a.components().count().cmp(&b.components().count()).then(a.cmp(b)));
    files.sort();
    Ok((directories, files))
}

pub(crate) fn checksum_prepositioned(path: &Path, disconnected: &tokio_util::sync::CancellationToken,
    check_access: impl Fn() -> Result<()>)
    -> Result<(String, fs::Metadata)> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let before = path.symlink_metadata()?;
    ensure!(before.is_file() && path.canonicalize()? == path, "请选择原文件路径");
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    let opened = file.metadata()?;
    ensure!(opened.is_file(), "请选择原文件路径");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(before.dev() == opened.dev() && before.ino() == opened.ino(), "文件已更改，请重试");
    }
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut total = 0u64;
    let mut next_check = 0u64;
    loop {
        if disconnected.is_cancelled() { return Err(control::stale()); }
        if total >= next_check {
            check_access()?;
            next_check = total + 4 * 1024 * 1024;
        }
        let count = file.read(&mut buffer)?;
        if count == 0 { break; }
        total += count as u64;
        hash.update(&buffer[..count]);
    }
    let final_open = file.metadata()?;
    ensure!(opened.len() == final_open.len() && opened.modified()? == final_open.modified()?, "文件已更改，请重试");
    unchanged_prepositioned(path, &opened)?;
    Ok((format!("{:x}", hash.finalize()), opened))
}

fn indexed_document(store: &Store, file: &ManagedFile) -> Result<Option<(String, String)>> {
    let path = store::path_text(&file.path)?;
    let connection = store.connection();
    let mut statement = connection.prepare_cached(
        "SELECT d.path,d.hash FROM enterprise_documents e JOIN documents d ON e.document_id=d.id
        WHERE e.file_id=?1 AND e.revision=?2 AND ((d.path=?3 AND d.hash=?4) OR EXISTS (
            SELECT 1 FROM conversions c WHERE c.output=d.path AND c.output_hash=d.hash
            AND c.source=?3 AND substr(c.source_hash,-64)=?4 AND c.valid=1)) LIMIT 1",
    )?;
    statement
        .query_row(
            params![file.id, file.revision, path, file.sha256],
            |r| Ok((r.get(0)?,r.get(1)?)),
        )
        .optional()
        .map_err(Into::into)
}

fn component(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty()
        || name.starts_with('.')
        || name.ends_with('.')
        || name.len() > 255
        || name
            .chars()
            .any(|ch| ch.is_control() || "<>:\"/\\|?*".contains(ch))
    {
        return Err(control::invalid());
    }
    Ok(name)
}

fn locked<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| anyhow::anyhow!("企业资料状态暂不可用"))
}

// Re-evaluate inherited permissions for each creator affected by a folder change.
fn revoke_job_access(db:&Connection,tenant:&str,changed:&str)->Result<()> {
    let rows=db.prepare("SELECT j.id,j.member_id,j.folder_id,a.source_folder_id FROM enterprise_online_jobs j
        LEFT JOIN enterprise_artifact_jobs a ON a.job_id=j.id JOIN tenant_members m ON m.id=j.member_id
        WHERE j.tenant_id=? AND m.state='active' ORDER BY j.member_id")?
        .query_map([tenant],|r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<String>>(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut cached:Option<(String,Tree)>=None;
    for (job,member,dest,source) in rows {
        if cached.as_ref().is_none_or(|(m,_)|m!=&member) {
            cached=Some((member.clone(),Tree::for_member(db,tenant,&member)?));
        }
        let tree=&cached.as_ref().unwrap().1;
        let affected=|id:&str|tree.lineage(id).map_or(true,|chain|chain.iter().rev().take_while(|f|!f.custom || f.id==changed).any(|f| f.id==changed));
        if !affected(&dest) && !source.as_deref().is_some_and(affected){continue}
        if tree.permit(&dest,2).is_err() || source.is_some_and(|f|tree.permit(&f,1).is_err()){
            control::jobs::suspend(db,&job,"acl")?;
        } else {
            db.execute("UPDATE enterprise_online_jobs SET scope_version=scope_version+1 WHERE id=?",[job])?;
        }
    }
    Ok(())
}

impl Tree {
    pub(super) fn load(db: &Connection, scope: &Scope) -> Result<Self> {
        Self::for_member(db,&scope.tenant_id,&scope.member_id)
    }

    pub(super) fn for_member(db:&Connection,tenant:&str,member:&str)->Result<Self> {
        let mut stmt = db.prepare(
            "SELECT id,parent_id,name,storage_name,permission_mode='custom' FROM folders
            WHERE tenant_id=? AND state='active'",
        )?;
        let folders = stmt
            .query_map([tenant], |r| {
                Ok(Folder {
                    id: r.get(0)?,
                    parent_id: r.get(1)?,
                    name: r.get(2)?,
                    storage_name: r.get(3)?,
                    custom: r.get(4)?,
                })
            })?
            .map(|row| row.map(|folder| (folder.id.clone(), folder)))
            .collect::<rusqlite::Result<_>>()?;
        let mut grants = db.prepare(
            "SELECT folder_id,MAX(level) FROM folder_permissions
            WHERE tenant_id=? AND (principal='tenant_all' OR member_id=?) GROUP BY folder_id",
        )?;
        let explicit = grants
            .query_map(params![tenant, member], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self { folders, explicit })
    }

    fn lineage(&self, id: &str) -> Result<Vec<&Folder>> {
        let mut chain = Vec::new();
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let folder = self.folders.get(current).ok_or_else(control::missing)?;
            ensure!(chain.len() < self.folders.len(), "目录关系无效");
            chain.push(folder);
            cursor = folder.parent_id.as_deref();
        }
        chain.reverse();
        Ok(chain)
    }

    fn permission_source(&self, id: &str) -> Result<Option<&Folder>> {
        Ok(self.lineage(id)?.into_iter().rev().find(|folder| folder.custom))
    }

    pub(super) fn level(&self, id: &str) -> Result<i64> {
        Ok(self.permission_source(id)?
            .and_then(|folder| self.explicit.get(&folder.id))
            .copied()
            .unwrap_or(0))
    }

    pub(super) fn permit(&self, id: &str, level: i64) -> Result<()> {
        if self.level(id)? < level {
            return Err(control::missing());
        }
        Ok(())
    }

    fn path(&self, root: &Path, id: &str) -> Result<PathBuf> {
        let mut path = root.to_path_buf();
        for folder in self.lineage(id)? {
            path.push(component(&folder.storage_name)?);
        }
        Ok(path)
    }
}

fn active_member(db: &Connection, tenant: &str, member: &str) -> Result<()> {
    let active = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM tenant_members m JOIN users u ON u.id=m.user_id
        WHERE m.tenant_id=? AND m.id=? AND m.state='active' AND u.enabled=1)",
        params![tenant, member],
        |r| r.get::<_, bool>(0),
    )?;
    if active {
        Ok(())
    } else {
        Err(control::missing())
    }
}

fn folder_grants(db: &Connection, tenant: &str, folder: &str) -> Result<Vec<Grant>> {
    let mut stmt = db.prepare(
        "SELECT member_id,level FROM folder_permissions WHERE tenant_id=? AND folder_id=?",
    )?;
    let grants = stmt.query_map(params![tenant, folder], |r| {
        Ok(Grant { member_id: r.get(0)?, level: r.get(1)? })
    })?.collect::<rusqlite::Result<_>>()?;
    Ok(grants)
}

fn assign(db: &Connection, tenant: &str, folder: &str, grant: &Grant) -> Result<()> {
    if !(1..=3).contains(&grant.level) || grant.member_id.is_none() && grant.level == 3 {
        return Err(control::invalid());
    }
    if let Some(member) = &grant.member_id {
        active_member(db, tenant, member)?;
    }
    let principal = if grant.member_id.is_some() {
        "user"
    } else {
        "tenant_all"
    };
    db.execute(
        "INSERT INTO folder_permissions(tenant_id,folder_id,principal,member_id,level)
        VALUES(?,?,?,?,?) ON CONFLICT DO UPDATE SET level=excluded.level",
        params![tenant, folder, principal, grant.member_id, grant.level],
    )?;
    Ok(())
}

fn checked_directory(path: &Path) -> Result<()> {
    ensure!(
        path.is_dir() && path.canonicalize()? == path,
        "企业资料目录路径不可用"
    );
    Ok(())
}

// Keep the identity of the directory selected by the authorized user. A
// replacement at the same pathname must never be deleted during recovery.
fn deletion_directory_identity(path: &Path) -> Result<String> {
    checked_directory(path)?;
    let metadata = fs::symlink_metadata(path)?;
    ensure!(metadata.is_dir(), "目录删除路径无效");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        anyhow::bail!("企业服务目录恢复仅支持 Unix 系统")
    }
}

fn path_is_missing(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error.into()),
    }
}

fn finish_folder_deletion(data: &Path, store: &Store, path: &Path, operation: &str, identity: &str) -> Result<()> {
    Uuid::parse_str(operation)?;
    let library = data.join("web-library");
    ensure!(path.starts_with(&library) && path != library, "待删除目录路径无效");
    checked_directory(path.parent().context("待删除目录缺少上级目录")?)?;
    let staging = data.join(".staging");
    fs::create_dir_all(&staging)?;
    checked_directory(&staging)?;
    let quarantine = staging.join(format!("folder-delete-{operation}"));
    let marker: Option<String> = store.connection().query_row(
        "SELECT action FROM enterprise_maintenance_commits WHERE operation_id=?", [operation], |row| row.get(0),
    ).optional()?;
    if marker.is_none() {
        ensure!(path_is_missing(&quarantine)? && deletion_directory_identity(path)? == identity, "待删除目录已被外部修改");
        store.remove_enterprise_folder(path, operation)?;
        test_file_publish_crash("folder_delete_after_index_commit");
    } else {
        ensure!(marker.as_deref() == Some("delete_folder"), "目录删除恢复标记不符");
    }
    match path.symlink_metadata() {
        Ok(_) => {
            ensure!(path_is_missing(&quarantine)? && deletion_directory_identity(path)? == identity, "待删除目录已被外部修改");
            fs::rename(path, &quarantine)?;
            test_file_publish_crash("folder_delete_after_quarantine");
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    match quarantine.symlink_metadata() {
        Ok(_) => {
            ensure!(deletion_directory_identity(&quarantine)? == identity, "暂存的待删除目录已被外部修改");
            fs::remove_dir_all(&quarantine)?;
            test_file_publish_crash("folder_delete_after_delete");
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn checked_folder_rules(service: &Service, root: &Path, path: &Path) -> Result<()> {
    // Rules are read from each ancestor. Never follow a rules symlink or
    // overwrite a separately registered original.
    let mut current = path;
    loop {
        let rules = current.join(".sagignore");
        match rules.symlink_metadata() {
            Ok(metadata) if !metadata.is_file() => return Err(control::conflict()),
            Ok(_) => {},
            Err(error) if error.kind() == io::ErrorKind::NotFound => {},
            Err(error) => return Err(error.into()),
        }
        if current == root { break; }
        current = current.parent().ok_or_else(control::conflict)?;
    }
    let rules = store::path_text(&path.join(".sagignore"))?;
    let registered: bool = service.store.connection().query_row(
        "SELECT EXISTS(SELECT 1 FROM managed_files WHERE path=? AND state<>'deleted')",
        [&rules], |row| row.get(0))?;
    if registered { return Err(control::conflict()); }
    Ok(())
}

fn cli_folder_options(service: &Service, root: &Path, path: &Path, extensions: &[String]) -> Result<sag_protocol::types::FolderIndexOptions> {
    checked_folder_rules(service, root, path)?;
    let settings = service.store.settings()?;
    let mut rules = crate::folder_index::Rules::new(root, &settings)?;
    let mut options = rules.directory(path)?.clone();
    options.extensions = Some(extensions.to_vec());
    options.convert_other_formats = false;
    Ok(options)
}

fn cli_write_folder_options(service: &Service, root: &Path, path: &Path, extensions: &[String]) -> Result<()> {
    crate::folder_index::write(path, &cli_folder_options(service, root, path, extensions)?)
}

impl Library {
    fn key_folders(db: &Connection, scope: &Scope, folders: &[String]) -> Result<Vec<String>> {
        let unique: BTreeSet<_> = folders.iter().cloned().collect();
        if unique.is_empty() || unique.len() > 1000 { return Err(control::invalid()); }
        let tree = Tree::load(db,scope)?;
        for folder in &unique { tree.permit(folder,3)?; }
        Ok(unique.into_iter().collect())
    }

    pub(crate) fn create_key(&self, control: &Control, caller: &Scope, input: KeyCreate, request: &str) -> Result<serde_json::Value> {
        let name = control::name(&input.name)?;
        // Key creation takes seconds, while the browser displays a JavaScript Date in milliseconds.
        const MAX_DATE_SECONDS: i64 = 8_640_000_000_000;
        if input.expires_at.is_some_and(|expiry| expiry <= control::now() || expiry > MAX_DATE_SECONDS) {
            return Err(control::invalid());
        }
        let secret = format!("sag_{}",control::token());
        let id = control::id();
        let digest = control::digest(&secret);
        control.write_scoped(caller,|db,scope| {
            let folders = Self::key_folders(db,scope,&input.folders)?;
            db.execute("INSERT INTO enterprise_api_keys(id,tenant_id,member_id,user_id,name,digest,prefix,created_at,expires_at)
                VALUES(?,?,?,?,?,?,?,?,?)",params![id,scope.tenant_id,scope.member_id,scope.session.user_id,name,digest,
                    &secret[..12],control::now(),input.expires_at])?;
            for folder in folders { db.execute("INSERT INTO enterprise_api_key_folders VALUES(?,?,?)",params![id,scope.tenant_id,folder])?; }
            control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"api_key_created",&id)?;
            Ok(())
        })?;
        Ok(serde_json::json!({"key":secret}))
    }

    pub(crate) fn list_keys(&self, control: &Control, caller: &Scope) -> Result<serde_json::Value> {
        control.read_scoped(caller,|db,scope| {
            let mut query = db.prepare("SELECT id,name,prefix,created_at,expires_at,last_used_at FROM enterprise_api_keys
                WHERE tenant_id=? AND member_id=? AND revoked_at IS NULL ORDER BY created_at DESC,id")?;
            let rows = query.query_map(params![scope.tenant_id,scope.member_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,
                r.get::<_,String>(2)?,r.get::<_,i64>(3)?,r.get::<_,Option<i64>>(4)?,r.get::<_,Option<i64>>(5)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut result = Vec::new();
            for (id,name,prefix,created,expires,last_used) in rows {
                let mut query = db.prepare("SELECT folder_id FROM enterprise_api_key_folders WHERE key_id=? ORDER BY folder_id")?;
                let paths = query.query_map([&id],|row|row.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
                result.push(serde_json::json!({"id":id,"name":name,"prefix":prefix,"created_at":created*1000,
                    "expires_at":expires.map(|time|time.saturating_mul(1000)),"last_used_at":last_used.map(|time|time*1000),
                    "copyable":false,"scope":{"type":"folders","paths":paths}}));
            }
            Ok(serde_json::json!(result))
        })
    }

    pub(crate) fn update_key(&self, control: &Control, caller: &Scope, input: KeyUpdate, request: &str) -> Result<()> {
        control.write_scoped(caller,|db,scope| {
            let folders = Self::key_folders(db,scope,&input.folders)?;
            if db.execute("UPDATE enterprise_api_keys SET scope_version=scope_version+1 WHERE id=? AND tenant_id=? AND member_id=? AND revoked_at IS NULL",
                params![input.id,scope.tenant_id,scope.member_id])? != 1 { return Err(control::missing()); }
            db.execute("DELETE FROM enterprise_api_key_folders WHERE key_id=?",[&input.id])?;
            for folder in folders { db.execute("INSERT INTO enterprise_api_key_folders VALUES(?,?,?)",params![input.id,scope.tenant_id,folder])?; }
            control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"api_key_scope_changed",&input.id)
        })
    }

    pub(crate) fn revoke_key(&self, control: &Control, caller: &Scope, input: KeyRevoke, request: &str) -> Result<()> {
        control.write_scoped(caller,|db,scope| {
            if db.execute("UPDATE enterprise_api_keys SET revoked_at=?,scope_version=scope_version+1 WHERE id=? AND tenant_id=? AND member_id=? AND revoked_at IS NULL",
                params![control::now(),input.id,scope.tenant_id,scope.member_id])? != 1 { return Err(control::missing()); }
            control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"api_key_revoked",&input.id)
        })
    }

    fn tenant_configuration_allowed(db: &Connection, scope: &Scope) -> Result<bool> {
        if !matches!(scope.role.as_str(), "owner" | "admin") {
            return Ok(false);
        }
        let tree = Tree::load(db, scope)?;
        for id in tree.folders.keys() {
            if tree.level(id)? < 3 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) fn can_configure(&self, control: &Control, caller: &Scope) -> Result<bool> {
        control.read_scoped(caller, Self::tenant_configuration_allowed)
    }

    fn ensure_managed_roots(tree: &Tree, service: &Service) -> Result<()> {
        let base = service.data_dir.join("web-library");
        for root in service.store.roots()? {
            let folder = tree.folders.values().find_map(|item| {
                if item.parent_id.is_none() && tree.path(&base, &item.id).ok().as_deref() == Some(Path::new(&root.path)) {
                    Some(item.id.as_str())
                } else { None }
            }).ok_or_else(control::conflict)?;
            Self::managed_subtree(tree, folder)?;
        }
        Ok(())
    }

    pub(crate) fn remove_all_roots(&self, control: &Control, caller: &Scope, request: &str) -> Result<()> {
        let service = self.service(control, caller)?;
        let operation = control::id();
        control.write_scoped(caller, |db, scope| {
            if !Self::tenant_configuration_allowed(db, scope)? { return Err(control::denied()); }
            Self::ensure_managed_roots(&Tree::load(db, scope)?, &service)?;
            db.execute("INSERT INTO enterprise_maintenance_intents(tenant_id,member_id,operation_id,action,request_id) VALUES(?,?,?,'remove_roots',?)",
                params![scope.tenant_id,scope.member_id,operation,request])?;
            Ok(())
        })?;
        test_file_publish_crash("roots_after_intent");
        let mut committed = false;
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            if !Self::tenant_configuration_allowed(db, scope)? { return Err(control::denied()); }
            Self::ensure_managed_roots(&Tree::load(db, scope)?, &service)?;
            service.store.exclude_all_enterprise_roots(&operation)?;
            committed = true;
            test_file_publish_crash("roots_after_tenant_commit");
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request, "tenant_roots_removed", &scope.tenant_id)?;
            ensure!(db.execute("DELETE FROM enterprise_maintenance_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "租户维护记录无效");
            Ok(())
        });
        if let Err(error) = result {
            if !committed {
                if let Err(cleanup) = control.write(|db| {
                    db.execute("DELETE FROM enterprise_maintenance_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                        params![caller.tenant_id,caller.member_id,operation])?;
                    Ok(())
                }) { eprintln!("移除目录操作记录待恢复：{cleanup:#}"); }
                return Err(error);
            }
            eprintln!("移除目录操作待恢复：{error:#}");
            return Err(control::Rejected(503, "maintenance_recovery_required", "目录操作未完成，请联系部署者检查并重启服务以完成恢复").into());
        }
        test_file_publish_crash("roots_after_control_commit");
        if let Err(error) = service.store.connection().execute(
            "DELETE FROM enterprise_maintenance_commits WHERE operation_id=?", [&operation]) {
            eprintln!("目录移除恢复标记清理失败：{error}");
        }
        let watches = service.scan.send(IndexRequest::SyncWatches);
        let _ = service.events.send((None, sag_protocol::EventEnvelope {
            request_id:Some(request.to_owned()), event:sag_protocol::ServiceEvent::DataChanged,
        }));
        if watches.is_err() {
            return Err(control::Rejected(503, "watch_update_failed", "文件夹已移除，但监听更新失败，请重启服务").into());
        }
        if service.store.reclaim_enterprise_indexes().is_err() {
            return Err(control::Rejected(409, "reclaim_failed", "文件夹已移除，但索引空间回收未完成").into());
        }
        Ok(())
    }

    pub(crate) fn clear_tenant_data(&self, control: &Control, caller: &Scope, request: &str) -> Result<()> {
        let service = self.service(control, caller)?;
        let _online = service.online_import.exclusive()?;
        let _artifacts = service.agent_artifacts.exclusive()?;
        let operation = control::id();
        control.write_scoped(caller, |db, scope| {
            if !Self::tenant_configuration_allowed(db, scope)? { return Err(control::denied()); }
            Self::ensure_managed_roots(&Tree::load(db, scope)?, &service)?;
            db.execute("INSERT INTO enterprise_maintenance_intents(tenant_id,member_id,operation_id,action,request_id) VALUES(?,?,?,'clear',?)",
                params![scope.tenant_id,scope.member_id,operation,request])?;
            Ok(())
        })?;
        test_file_publish_crash("clear_after_intent");
        let mut committed = false;
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            if !Self::tenant_configuration_allowed(db, scope)? { return Err(control::denied()); }
            Self::ensure_managed_roots(&Tree::load(db, scope)?, &service)?;
            // The marker is committed in the same transaction as the tenant reset.
            service.store.clear_enterprise_data(&operation)?;
            committed = true;
            test_file_publish_crash("clear_after_tenant_commit");
            clear_tenant_files(&service.data_dir, Some(&service))?;
            test_file_publish_crash("clear_after_files");
            finish_tenant_clear(db, &scope.tenant_id, &scope.member_id, request)?;
            ensure!(db.execute("DELETE FROM enterprise_maintenance_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "租户清空记录无效");
            Ok(())
        });
        if let Err(error) = result {
            if !committed {
                // No tenant transaction committed: remove the unused intent.
                if let Err(cleanup) = control.write(|db| {
                    db.execute("DELETE FROM enterprise_maintenance_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                        params![caller.tenant_id,caller.member_id,operation])?;
                    Ok(())
                }) { eprintln!("清空操作记录待恢复：{cleanup:#}"); }
            } else {
                // A live service may have cached settings; leave this tenant blocked
                // until startup recovery completes all disk and control changes.
                eprintln!("租户清空操作待恢复：{error:#}");
                return Err(control::Rejected(503, "maintenance_recovery_required", "知识库清理未完成，请联系部署者检查并重启服务以完成恢复").into());
            }
            return Err(error);
        }
        test_file_publish_crash("clear_after_control_commit");
        if let Err(error) = service.store.connection().execute(
            "DELETE FROM enterprise_maintenance_commits WHERE operation_id=?", [&operation]) {
            eprintln!("租户清空恢复标记清理失败：{error}");
        }
        let watches = service.scan.send(IndexRequest::SyncWatches);
        for event in [sag_protocol::ServiceEvent::DataChanged, sag_protocol::ServiceEvent::SettingsChanged] {
            let _ = service.events.send((None, sag_protocol::EventEnvelope { request_id:Some(request.to_owned()), event }));
        }
        let reclaimed = service.store.reclaim_enterprise_indexes().is_ok();
        if watches.is_err() || !reclaimed {
            return Err(control::Rejected(409, "clear_incomplete", "知识库数据已清除，但部分清理未完成；请检查服务后重试").into());
        }
        Ok(())
    }

    pub(crate) fn configure<T>(
        &self,
        control: &Control,
        caller: &Scope,
        request: &str,
        action: &str,
        apply: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        control.write_scoped(caller, |db, scope| {
            if !Self::tenant_configuration_allowed(db, scope)? {
                return Err(control::denied());
            }
            let value = apply()?;
            control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request, action, &scope.tenant_id)?;
            Ok(value)
        })
    }

    pub(crate) fn service(&self, control: &Control, caller: &Scope) -> Result<Arc<Service>> {
        control.read_scoped(caller, |_, _| Ok(()))?;
        self.tenant_service(control, &caller.tenant_id)
    }

    fn tenant_service(&self, control: &Control, tenant: &str) -> Result<Arc<Service>> {
        let mut services = locked(&self.services)?;
        if let Some(service) = services.get(tenant) {
            return Ok(service.clone());
        }
        let path = mode::tenant_path(&control.data, tenant)?;
        let service = Service::open_enterprise(path, tenant)?;
        crate::online_import::recover_interrupted(&service)?;
        services.insert(tenant.to_owned(), service.clone());
        Ok(service)
    }

    pub(crate) async fn finish(&self) -> Result<()> {
        let services = std::mem::take(&mut *locked(&self.services)?);
        for service in services.into_values() {
            service.finish().await?;
        }
        Ok(())
    }

    pub(crate) fn folders(&self, control: &Control, caller: &Scope) -> Result<Vec<FolderView>> {
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            let policy = DownloadPolicy::load(db, &scope.tenant_id)?;
            let mut visible = Vec::new();
            for folder in tree.folders.values() {
                let level = tree.level(&folder.id)?;
                if level == 0 {
                    continue;
                }
                let parent = folder
                    .parent_id
                    .as_ref()
                    .filter(|p| tree.level(p).is_ok_and(|level| level > 0))
                    .cloned();
                visible.push(FolderView {
                    id: folder.id.clone(),
                    parent_id: parent,
                    name: folder.name.clone(),
                    level,
                    can_download_original: policy.allows(level),
                    custom: folder.custom,
                });
            }
            visible.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
            Ok(visible)
        })
    }

    pub(crate) fn create(
        &self,
        control: &Control,
        caller: &Scope,
        input: FolderCreation,
        request: &str,
    ) -> Result<String> {
        let name = component(&input.name)?;
        let signature = store::hash(&serde_json::to_vec(&input)?);
        let operation = input.operation_id.to_string();
        let service = self.service(control, caller)?;
        let root = service.data_dir.join("web-library");
        let (id,storage,ready)=control.write_scoped(caller,|db,scope| {
            let previous=db.query_row("SELECT c.folder_id,c.signature,f.storage_name,f.state FROM folder_creations c
                JOIN folders f ON f.id=c.folder_id WHERE c.tenant_id=? AND c.member_id=? AND c.operation_id=?",
                params![scope.tenant_id,scope.member_id,operation],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,
                    r.get::<_,String>(2)?,r.get::<_,String>(3)?))).optional()?;
            let tree=Tree::load(db,scope)?;
            if let Some(parent)=&input.parent_id {
                tree.permit(parent,2)?;
                if service.store.is_excluded(&tree.path(&root, parent)?)? { return Err(control::missing()); }
            }
            else if !matches!(scope.role.as_str(),"owner"|"admin") { return Err(control::denied()); }
            if let Some((id,stored,storage,state))=previous {
                if stored!=signature || state=="deleted" { return Err(control::conflict()); }
                return Ok((id,storage,state=="active"));
            }
            let occupied=db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE tenant_id=? AND parent_id IS ?
                AND name=? AND state<>'deleted')",params![scope.tenant_id,input.parent_id,name],|r|r.get::<_,bool>(0))?;
            if occupied { return Err(control::conflict()); }
            let id=control::id();
            let used=db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE tenant_id=? AND parent_id IS ? AND storage_name=?)",
                params![scope.tenant_id,input.parent_id,name],|r|r.get::<_,bool>(0))?;
            let storage=if used { format!("folder-{id}") } else { name.to_owned() };
            let permission_mode=if input.parent_id.is_some() { "inherit" } else { "custom" };
            db.execute("INSERT INTO folders(id,tenant_id,parent_id,name,storage_name,state,created_by,permission_mode)
                VALUES(?,?,?,?,?,'pending',?,?)",params![id,scope.tenant_id,input.parent_id,name,storage,scope.session.user_id,permission_mode])?;
            if permission_mode=="custom" {
                let manager=input.manager_id.clone().unwrap_or_else(||scope.member_id.clone());
                assign(db,&scope.tenant_id,&id,&Grant {member_id:Some(manager),level:3})?;
            }
            db.execute("INSERT INTO folder_creations VALUES(?,?,?,?,?)",
                params![scope.tenant_id,scope.member_id,operation,id,signature])?;
            Ok((id,storage,false))
        })?;
        if ready {
            return Ok(id);
        }
        let registered = control.write_scoped(caller, |db, scope| {
            let current = db
                .query_row(
                    "SELECT state FROM folders WHERE tenant_id=? AND id=?",
                    params![scope.tenant_id, id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .ok_or_else(control::missing)?;
            if current == "active" {
                return Ok(None);
            }
            if current != "pending" {
                return Err(control::missing());
            }
            let tree = Tree::load(db, scope)?;
            let mut parent = if let Some(parent) = &input.parent_id {
                tree.permit(parent, 2)?;
                tree.path(&root, parent)?
            } else {
                root.clone()
            };
            checked_directory(&parent)?;
            if service.store.is_excluded(&parent)? { return Err(control::missing()); }
            parent.push(&storage);
            match fs::create_dir(&parent) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    checked_directory(&parent)?
                }
                Err(error) => return Err(error.into()),
            }
            let registered = if input.parent_id.is_none() {
                Some(service.store.add_root(&parent)?)
            } else {
                None
            };
            db.execute("UPDATE folders SET state='active' WHERE id=?", [&id])?;
            shares::created(db, scope, request, &id)?;
            control::require_governance(db, &scope.tenant_id)?;
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(
                db,
                Some(&scope.tenant_id),
                Some(&scope.member_id),
                request,
                "folder_created",
                &id,
            )?;
            Ok(registered)
        })?;
        if let Some(root) = registered {
            service
                .scan
                .send(IndexRequest::ResetWatch { root: root.clone() })?;
            indexer::queue_scan(&service.store, &service.scan, root)?;
        }
        Ok(id)
    }

    pub(crate) fn permission_snapshot(
        &self,
        control: &Control,
        caller: &Scope,
        folder: &str,
    ) -> Result<serde_json::Value> {
        control.read_browser_snapshot(caller, |db, scope| {
            Tree::load(db, scope)?.permit(folder, 3)?;
            let grants = folder_grants(db, &scope.tenant_id, folder)?;
            let mut stmt = db.prepare(
                "SELECT m.id,u.login FROM tenant_members m JOIN users u ON u.id=m.user_id
                WHERE m.tenant_id=? AND m.state='active' AND u.enabled=1 ORDER BY u.login",
            )?;
            let subjects: Vec<(String, String)> = stmt
                .query_map([&scope.tenant_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(serde_json::json!({
                "grants": grants, "subjects": subjects, "acl_version": scope.acl_version
            }))
        })
    }

    pub(crate) fn permissions(
        &self,
        control: &Control,
        caller: &Scope,
        input: Permissions,
        request: &str,
    ) -> Result<()> {
        if caller.session.digest.starts_with("online:") { return Err(control::denied()); }
        control.write_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            tree.permit(&input.folder_id, 3)?;
            let folder = tree
                .folders
                .get(&input.folder_id)
                .ok_or_else(control::missing)?;
            if !input.custom && (folder.parent_id.is_none() || !input.grants.is_empty()) {
                return Err(control::invalid());
            }
            // The form replaces all grants, so even a reader-only edit can restore revoked access.
            control::check_version(scope.acl_version, input.acl_version)?;
            let previous = folder_grants(db, &scope.tenant_id, &folder.id)?;
            let old: HashMap<_, _> = previous.iter().map(|g| (&g.member_id, g.level)).collect();
            let next: HashMap<_, _> = input.grants.iter().map(|g| (&g.member_id, g.level)).collect();
            if next.len() != input.grants.len() {
                return Err(control::invalid());
            }
            db.execute(
                "UPDATE folders SET permission_mode=? WHERE id=?",
                params![if input.custom { "custom" } else { "inherit" }, folder.id],
            )?;
            // Preserve unchanged grants (including frozen members) in place.
            // Every new or modified individual grant requires an active member.
            for grant in &previous {
                if !next.contains_key(&grant.member_id) {
                    db.execute(
                        "DELETE FROM folder_permissions WHERE tenant_id=? AND folder_id=? AND member_id IS ?",
                        params![scope.tenant_id, folder.id, grant.member_id],
                    )?;
                }
            }
            for grant in &input.grants {
                if old.get(&grant.member_id) != Some(&grant.level) {
                    assign(db, &scope.tenant_id, &folder.id, grant)?;
                }
            }
            control::require_governance(db, &scope.tenant_id)?;
            revoke_job_access(db,&scope.tenant_id,&input.folder_id)?;
            if input.custom && !folder.custom {
                shares::detach(db, scope, request, &folder.id)?;
            }
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(
                db,
                Some(&scope.tenant_id),
                Some(&scope.member_id),
                request,
                "folder_acl_changed",
                &folder.id,
            )
        })
    }

    pub(crate) fn delete_folder(
        &self,
        control: &Control,
        caller: &Scope,
        folder: &str,
        request: &str,
    ) -> Result<()> {
        let service = self.service(control, caller)?;
        let operation = control::id();
        let (path, identity) = control.write_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            tree.permit(folder, 3)?;
            let path = tree.path(&service.data_dir.join("web-library"), folder)?;
            let identity = deletion_directory_identity(&path)?;
            if service.store.is_excluded(&path)? { return Err(control::missing()); }
            let mut descendants = Vec::new();
            for id in tree.folders.keys() {
                if tree.lineage(id)?.iter().any(|item| item.id == folder) {
                    tree.permit(id, 3)?;
                    descendants.push(id);
                }
            }
            for id in descendants {
                db.execute("UPDATE folders SET state='deleted' WHERE tenant_id=? AND id=?",
                    params![scope.tenant_id, id])?;
            }
            db.execute("INSERT INTO enterprise_folder_delete_intents(tenant_id,member_id,operation_id,folder_id,path,identity) VALUES(?,?,?,?,?,?)",
                params![scope.tenant_id,scope.member_id,operation,folder,store::path_text(&path)?,identity])?;
            revoke_job_access(db,&scope.tenant_id,folder)?;
            shares::deleted(db, scope, request, folder)?;
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request, "folder_deleted", folder)?;
            Ok((path, identity))
        })?;
        test_file_publish_crash("folder_delete_after_control_commit");
        if let Err(error) = finish_folder_deletion(&service.data_dir, &service.store, &path, &operation, &identity) {
            eprintln!("目录删除待恢复：{error:#}");
            return Err(control::Rejected(503, "folder_delete_recovery_required", "目录删除未完成，请联系部署者检查并重启服务以完成恢复").into());
        }
        if let Err(error) = control.write(|db| {
            ensure!(db.execute("DELETE FROM enterprise_folder_delete_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![caller.tenant_id,caller.member_id,operation])? == 1, "目录删除记录无效");
            Ok(())
        }) {
            eprintln!("目录删除记录待恢复：{error:#}");
            return Err(control::Rejected(503, "folder_delete_recovery_required", "目录删除未完成，请联系部署者检查并重启服务以完成恢复").into());
        }
        test_file_publish_crash("folder_delete_after_intent_cleanup");
        if let Err(error) = service.store.connection().execute("DELETE FROM enterprise_maintenance_commits WHERE operation_id=?", [&operation]) {
            eprintln!("目录删除恢复标记清理失败：{error}");
        }
        service.scan.send(IndexRequest::SyncWatches)?;
        Ok(())
    }

    fn managed_subtree(tree: &Tree, folder: &str) -> Result<HashSet<String>> {
        tree.permit(folder, 3)?;
        let mut descendants = HashSet::new();
        for id in tree.folders.keys() {
            if tree.lineage(id)?.iter().any(|item| item.id == folder) {
                tree.permit(id, 3)?;
                descendants.insert(id.clone());
            }
        }
        Ok(descendants)
    }

    pub(crate) fn managed_folder_path(&self, control: &Control, caller: &Scope, folder: &str) -> Result<PathBuf> {
        let service = self.service(control, caller)?;
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            Self::managed_subtree(&tree, folder)?;
            let path = tree.path(&service.data_dir.join("web-library"), folder)?;
            checked_directory(&path)?;
            Ok(path)
        })
    }

    pub(crate) fn folder_index_options(
        &self, control: &Control, caller: &Scope, folder: &str,
    ) -> Result<sag_protocol::types::FolderIndexOptions> {
        let service = self.service(control, caller)?;
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            tree.permit(folder, 3)?;
            let path = tree.path(&service.data_dir.join("web-library"), folder)?;
            checked_directory(&path)?;
            if service.store.is_excluded(&path)? { return Err(control::missing()); }
            let root = service.store.roots()?.into_iter().find(|root| path.starts_with(&root.path))
                .ok_or_else(control::missing)?;
            checked_folder_rules(&service, Path::new(&root.path), &path)?;
            service.store.folder_index_options(&path)
        })
    }

    pub(crate) fn save_folder_index_options(
        &self, control: &Control, caller: &Scope, folder: &str,
        options: &sag_protocol::types::FolderIndexOptions, rebuild: bool, request: &str,
        disconnected: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let service = self.service(control, caller)?;
        let operation = control::id();
        let staging = service.data_dir.join(".staging");
        fs::create_dir_all(&staging)?;
        checked_directory(&staging)?;
        let backup = staging.join(format!("{}-{operation}.folder-backup", caller.member_id));
        let (root, path, old_sha, new_sha) = control.write_scoped(caller, |db, scope| {
            if disconnected.is_cancelled() { return Err(control::stale()); }
            let tree = Tree::load(db, scope)?;
            Self::managed_subtree(&tree, folder)?;
            let path = tree.path(&service.data_dir.join("web-library"), folder)?;
            checked_directory(&path)?;
            if service.store.is_excluded(&path)? { return Err(control::missing()); }
            let root = service.store.roots()?.into_iter().find(|root| path.starts_with(&root.path))
                .ok_or_else(control::missing)?;
            checked_folder_rules(&service, Path::new(&root.path), &path)?;
            let rules = path.join(".sagignore");
            let old_sha = match rules.symlink_metadata() {
                Ok(_) => {
                    ensure!(rules.canonicalize()? == rules, "规则文件路径无效");
                    let old_sha = checksum(&rules)?;
                    fs::hard_link(&rules, &backup)?;
                    Some(old_sha)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            let new_sha = store::hash(crate::folder_index::render(&path, options)?.as_bytes());
            db.execute("INSERT INTO enterprise_folder_intents(tenant_id,member_id,operation_id,folder_id,directory,old_sha256,new_sha256,request_id)
                VALUES(?,?,?,?,?,?,?,?)",params![scope.tenant_id,scope.member_id,operation,folder,
                    store::path_text(&path)?,old_sha,new_sha,request])?;
            Ok((root.path, path, old_sha, new_sha))
        })?;
        test_file_publish_crash("folder_after_intent");
        let mut started = false;
        let mut published = false;
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            if disconnected.is_cancelled() { return Err(control::stale()); }
            let tree = Tree::load(db, scope)?;
            Self::managed_subtree(&tree, folder)?;
            let current = tree.path(&service.data_dir.join("web-library"), folder)?;
            if current != path || service.store.is_excluded(&current)? { return Err(control::conflict()); }
            checked_directory(&current)?;
            checked_folder_rules(&service, Path::new(&root), &current)?;
            let rules = current.join(".sagignore");
            let current_sha = match rules.symlink_metadata() {
                Ok(_) => { ensure!(rules.canonicalize()? == rules, "规则文件路径无效"); Some(checksum(&rules)?) }
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            if current_sha != old_sha || store::hash(crate::folder_index::render(&current, options)?.as_bytes()) != new_sha {
                return Err(control::conflict());
            }
            started = true;
            let updated = service.store.save_enterprise_folder_index_options(&current, options, rebuild, &operation, &new_sha)?;
            ensure!(updated == root, "索引根目录已改变");
            published = true;
            test_file_publish_crash("folder_after_tenant_commit");
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request,
                "folder_index_options_updated", folder)?;
            ensure!(db.execute("DELETE FROM enterprise_folder_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "目录索引操作记录无效");
            Ok(())
        });
        if let Err(error) = result {
            let recovery = if started {
                recover_file_intents(control, Some(&caller.tenant_id))
            } else {
                control.write(|db| {
                    db.execute("DELETE FROM enterprise_folder_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                        params![caller.tenant_id,caller.member_id,operation])?;
                    Ok(())
                })
            };
            match recovery {
                Ok(()) => {
                    if backup.exists() { fs::remove_file(&backup)?; }
                    if published { service.scan.send(IndexRequest::Paths { root:root.clone(), paths:vec![path.join(".sagignore")] })?; }
                }
                Err(recovery) => eprintln!("目录索引操作待恢复：{recovery:#}"),
            }
            return Err(error);
        }
        test_file_publish_crash("folder_after_control_commit");
        if backup.exists() { fs::remove_file(backup)?; }
        if let Err(error) = service.store.connection().execute("DELETE FROM enterprise_folder_index_commits WHERE operation_id=?", [&operation]) {
            eprintln!("目录索引恢复标记清理失败：{error}");
        }
        service.scan.send(IndexRequest::Paths { root, paths: vec![path.join(".sagignore")] })?;
        Ok(())
    }

    pub(crate) fn cli_folder_registered(&self, control: &Control, caller: &Scope, requested: &Path) -> Result<bool> {
        let service = self.service(control, caller)?;
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            let base = service.data_dir.join("web-library");
            Ok(tree.folders.values().any(|item| tree.path(&base, &item.id).ok().as_deref() == Some(requested)))
        })
    }

    fn cli_new_folder_target(db: &Connection, scope: &Scope, service: &Service, requested: &Path, changes_rules: bool)
        -> Result<(Option<String>, String, Option<String>)> {
        let base = service.data_dir.join("web-library");
        checked_directory(&base)?;
        checked_directory(requested)?;
        if !requested.starts_with(&base) || requested == base { return Err(control::denied()); }
        let tree = Tree::load(db, scope)?;
        for item in tree.folders.values() {
            if tree.path(&base, &item.id)?.starts_with(requested) { return Err(control::conflict()); }
        }
        let parent = requested.parent().ok_or_else(control::denied)?;
        let parent_id = if parent == base {
            if !matches!(scope.role.as_str(), "owner" | "admin") { return Err(control::denied()); }
            None
        } else {
            let id = tree.folders.values().find_map(|item| {
                tree.path(&base, &item.id).ok().filter(|path| path == parent).map(|_| item.id.clone())
            }).ok_or_else(control::denied)?;
            // Registering a new inherited child needs Write, just like the
            // workbench. Modifying its index rules still requires Manage.
            tree.permit(&id, if changes_rules { 3 } else { 2 })?;
            if service.store.is_excluded(parent)? { return Err(control::missing()); }
            Some(id)
        };
        let name = requested.file_name().and_then(|name| name.to_str()).ok_or_else(control::invalid)?;
        if component(name)? != name { return Err(control::invalid()); }
        let occupied: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE tenant_id=? AND parent_id IS ?
            AND ((name=? AND state<>'deleted') OR storage_name=?))",
            params![scope.tenant_id,parent_id,name,name], |row| row.get(0))?;
        if occupied { return Err(control::conflict()); }
        let roots = service.store.roots()?;
        let (root, status) = if parent_id.is_none() {
            if roots.iter().any(|root| requested.starts_with(&root.path) || Path::new(&root.path).starts_with(requested)) {
                return Err(control::conflict());
            }
            (store::path_text(requested)?, None)
        } else {
            let root = roots.into_iter().find(|root| requested.starts_with(&root.path)).ok_or_else(control::denied)?;
            (root.path, Some(root.status))
        };
        Ok((parent_id, root, status))
    }

    /// Register one prepositioned directory and its originals as a single
    /// scoped operation. Nothing is published until the complete tree is
    /// validated and every file has a stable fingerprint.
    pub(crate) fn cli_register_new_folder(&self, control: &Control, caller: &Scope, requested: &Path,
        request: &str, cli_version: u64, extensions: Option<&[String]>,
        disconnected: &tokio_util::sync::CancellationToken) -> Result<(String, String)> {
        let service = self.service(control, caller)?;
        let check = || control.read_scoped(caller, |_, _| {
            if disconnected.is_cancelled() || service.cli.access_version() != cli_version || !service.cli.access().enabled {
                return Err(control::stale());
            }
            Ok(())
        });
        check()?;
        control.read_scoped(caller, |db, scope| Self::cli_new_folder_target(db, scope, &service, requested, extensions.is_some()).map(|_| ()))?;
        let (directories, files) = prepositioned_tree(requested)?;
        let mut originals = Vec::with_capacity(files.len());
        for path in &files {
            let (sha, metadata) = checksum_prepositioned(path, disconnected, &check)?;
            originals.push((path.clone(), sha, metadata));
        }
        let operation = control::id();
        let staging = service.data_dir.join(".staging");
        if extensions.is_some() { fs::create_dir_all(&staging)?; checked_directory(&staging)?; }
        let backup = staging.join(format!("{}-{operation}.cli-registration-backup", caller.member_id));
        let mut made_backup = false;
        let plan = control.write_scoped(caller, |db, scope| {
            if disconnected.is_cancelled() || service.cli.access_version() != cli_version || !service.cli.access().enabled { return Err(control::stale()); }
            let (parent_id, root, status) = Self::cli_new_folder_target(db, scope, &service, requested, extensions.is_some())?;
            if extensions.is_some() && status.as_deref().is_some_and(|status| matches!(status, "pending" | "indexing")) {
                anyhow::bail!("此文件夹正在索引，请完成后再修改索引设置");
            }
            let identity = deletion_directory_identity(requested)?;
            let (current_directories, current_files) = prepositioned_tree(requested)?;
            if current_directories != directories || current_files != files { return Err(control::conflict()); }
            for (path, _, metadata) in &originals { unchanged_prepositioned(path, metadata)?; }
            let (old_rules,new_rules) = if let Some(extensions) = extensions {
                let options = cli_folder_options(&service, Path::new(&root), requested, extensions)?;
                let rules = requested.join(".sagignore");
                let old = match rules.symlink_metadata() {
                    Ok(_) => { ensure!(rules.canonicalize()? == rules, "规则文件路径无效"); let sha=checksum(&rules)?;
                        fs::hard_link(&rules,&backup)?; made_backup=true; Some(sha) }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                (old, Some(store::hash(crate::folder_index::render(requested,&options)?.as_bytes())))
            } else { (None,None) };
            db.execute("INSERT INTO enterprise_cli_registration_intents(tenant_id,member_id,operation_id,kind,path,identity,root,rules_used,old_rules_sha256,new_rules_sha256) VALUES(?,?,?,'folder',?,?,?,?,?,?)",
                params![scope.tenant_id,scope.member_id,operation,store::path_text(requested)?,identity,root,
                    i64::from(extensions.is_some()),old_rules,new_rules])?;
            Ok(CliRegistrationPlan { path:requested.to_owned(), root, identity, top_level:parent_id.is_none(), old_rules, new_rules })
        });
        let plan = match plan { Ok(plan) => plan, Err(error) => { if made_backup { let _ = fs::remove_file(&backup); } return Err(error); } };
        test_file_publish_crash("cli_registration_after_intent");
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            if disconnected.is_cancelled() || service.cli.access_version() != cli_version || !service.cli.access().enabled { return Err(control::stale()); }
            let (parent_id, root, status) = Self::cli_new_folder_target(db, scope, &service, requested, extensions.is_some())?;
            if root != plan.root || parent_id.is_none() != plan.top_level || deletion_directory_identity(requested)? != plan.identity { return Err(control::stale()); }
            if extensions.is_some() && status.as_deref().is_some_and(|status| matches!(status, "pending" | "indexing")) {
                anyhow::bail!("此文件夹正在索引，请完成后再修改索引设置");
            }
            let (current_directories, current_files) = prepositioned_tree(requested)?;
            if current_directories != directories || current_files != files { return Err(control::conflict()); }
            for (path, _, metadata) in &originals { unchanged_prepositioned(path, metadata)?; }
            if let Some(extensions) = extensions {
                let options = cli_folder_options(&service, Path::new(&root), requested, extensions)?;
                let rules=requested.join(".sagignore");
                let old=match rules.symlink_metadata() {
                    Ok(_) => { ensure!(rules.canonicalize()? == rules, "规则文件路径无效"); Some(checksum(&rules)?) }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                if old != plan.old_rules || Some(store::hash(crate::folder_index::render(requested,&options)?.as_bytes())) != plan.new_rules { return Err(control::conflict()); }
                cli_write_folder_options(&service, Path::new(&root), requested, extensions)?;
                ensure!(Some(checksum(&rules)?) == plan.new_rules, "索引规则已被外部修改");
                test_file_publish_crash("cli_registration_after_rules");
            }
            let mut ids: HashMap<PathBuf, String> = HashMap::new();
            for directory in &directories {
                let parent = if directory == requested { parent_id.as_deref() } else {
                    Some(ids.get(directory.parent().ok_or_else(control::invalid)?).ok_or_else(control::conflict)?.as_str())
                };
                let name = directory.file_name().and_then(|name| name.to_str()).ok_or_else(control::invalid)?;
                let id = control::id();
                let mode = if parent.is_some() { "inherit" } else { "custom" };
                db.execute("INSERT INTO folders(id,tenant_id,parent_id,name,storage_name,state,created_by,permission_mode)
                    VALUES(?,?,?,?,?,'active',?,?)", params![id,scope.tenant_id,parent,name,name,scope.session.user_id,mode])?;
                if parent.is_none() { assign(db, &scope.tenant_id, &id, &Grant { member_id:Some(scope.member_id.clone()), level:3 })?; }
                ids.insert(directory.clone(), id);
            }
            let folder = ids.get(requested).ok_or_else(control::conflict)?.clone();
            let mut connection = service.store.connection();
            let tx = connection.transaction()?;
            if parent_id.is_none() {
                let name = requested.file_name().and_then(|name| name.to_str()).ok_or_else(control::invalid)?;
                tx.execute("INSERT INTO roots(path,name) VALUES(?,?)", params![root,name])?;
            }
            let mut registered = Vec::<(String,String,String)>::new();
            for (path, sha, _) in &originals {
                let parent = ids.get(path.parent().ok_or_else(control::invalid)?).ok_or_else(control::conflict)?;
                let name = path.file_name().and_then(|name| name.to_str()).ok_or_else(control::invalid)?;
                let id=control::id();let path=store::path_text(path)?;
                tx.execute("INSERT INTO managed_files(id,folder_id,name,path,sha256,revision,state,uploaded_by)
                    VALUES(?,?,?,?,?,1,'active',?)", params![id,parent,name,path,sha,scope.session.user_id])?;
                registered.push((id,path,sha.clone()));
            }
            tx.execute("INSERT INTO enterprise_cli_registration_commits(operation_id,kind,path,root,top_level,files,old_exclusion_root) VALUES(?,'folder',?,?,?,?,NULL)",
                params![operation,store::path_text(requested)?,root,i64::from(parent_id.is_none()),serde_json::to_string(&registered)?])?;
            if disconnected.is_cancelled() { return Err(control::stale()); }
            control::require_governance(db, &scope.tenant_id)?;
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request, "cli_folder_added", &folder)?;
            tx.commit()?;
            test_file_publish_crash("cli_registration_after_tenant_commit");
            ensure!(db.execute("DELETE FROM enterprise_cli_registration_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "CLI 登记记录无效");
            Ok((folder, root, parent_id.is_none()))
        });
        let (folder, root, top_level) = match result {
            Ok(result) => result,
            Err(error) => match recover_file_intents(control, Some(&caller.tenant_id)) {
                Ok(()) => { let _ = service.scan.send(IndexRequest::SyncWatches); return Err(error); }
                Err(recovery) => { eprintln!("CLI 目录登记待恢复：{recovery:#}");
                    return Err(control::Rejected(503,"cli_registration_recovery_required","目录登记未完成，请联系部署者检查并重启服务以完成恢复").into()); }
            },
        };
        test_file_publish_crash("cli_registration_after_control_commit");
        if made_backup && backup.exists() { fs::remove_file(&backup)?; }
        if let Err(error) = service.store.connection().execute("DELETE FROM enterprise_cli_registration_commits WHERE operation_id=?", [&operation]) {
            eprintln!("CLI 登记恢复标记清理失败：{error}");
        }
        if top_level { service.scan.send(IndexRequest::ResetWatch { root:root.clone() })?; }
        else { service.scan.send(IndexRequest::SyncWatches)?; }
        Ok((folder, root))
    }

    /// Reconcile newly placed files and subfolders when an already registered
    /// directory is added again, while keeping explicitly removed paths hidden.
    pub(crate) fn cli_reconcile_folder(&self, control: &Control, caller: &Scope, requested: &Path,
        request: &str, cli_version: u64, disconnected: &tokio_util::sync::CancellationToken) -> Result<()> {
        let service = self.service(control, caller)?;
        let (known_folders, active_files, excluded) = control.read_scoped(caller, |db, scope| {
            if disconnected.is_cancelled() || service.cli.access_version() != cli_version || !service.cli.access().enabled {
                return Err(control::stale());
            }
            let tree = Tree::load(db, scope)?;
            let base = service.data_dir.join("web-library");
            let folder = tree.folders.values().find_map(|item| {
                tree.path(&base, &item.id).ok().filter(|path| path == requested).map(|_| item.id.clone())
            }).ok_or_else(control::denied)?;
            Self::managed_subtree(&tree, &folder)?;
            let mut folders = HashSet::new();
            for item in tree.folders.values() { folders.insert(tree.path(&base, &item.id)?); }
            let index = service.store.connection();
            let mut query = index.prepare("SELECT path FROM managed_files WHERE state='active'")?;
            let files = query.query_map([], |row| row.get::<_,String>(0))?
                .collect::<rusqlite::Result<HashSet<_>>>()?;
            drop(query);
            drop(index);
            let excluded = service.store.excluded_directories()?.into_iter().map(PathBuf::from).collect::<Vec<_>>();
            Ok((folders, files, excluded))
        })?;
        let mut new_directories = Vec::<PathBuf>::new();
        let mut new_directory_set = HashSet::<PathBuf>::new();
        let mut new_files = Vec::<PathBuf>::new();
        let entries = walkdir::WalkDir::new(requested).follow_links(false).into_iter().filter_entry(|entry| {
            entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
                && !entry.file_type().is_symlink()
                && !excluded.iter().any(|path| entry.path().starts_with(path))
        });
        for entry in entries {
            let entry = entry?;
            if disconnected.is_cancelled() { return Err(control::stale()); }
            let path = entry.path();
            if path == requested { continue; }
            let name = path.file_name().and_then(|name| name.to_str()).ok_or_else(control::invalid)?;
            if component(name)? != name { return Err(control::invalid()); }
            if entry.file_type().is_dir() {
                checked_directory(path)?;
                if !known_folders.contains(path) && !path.ancestors().skip(1).any(|parent| new_directory_set.contains(parent)) {
                    new_directories.push(path.to_owned());
                    new_directory_set.insert(path.to_owned());
                }
            } else if entry.file_type().is_file() {
                if !active_files.contains(&store::path_text(path)?) {
                    new_files.push(path.to_owned());
                }
            } else {
                return Err(control::invalid());
            }
        }
        let mut current = caller.clone();
        let advance = |previous: &Scope| -> Result<Scope> {
            let next = control.scope(&previous.session, &previous.tenant_id, previous.session.scope_version)?;
            if next.member_id != previous.member_id || previous.acl_version.checked_add(1) != Some(next.acl_version) {
                return Err(control::stale());
            }
            Ok(next)
        };
        for directory in &new_directories {
            self.cli_register_new_folder(control, &current, directory, request, cli_version, None, disconnected)
                .context("部分新资料可能已登记，请检查后重试")?;
            current = advance(&current)?;
        }
        for file in new_files {
            if file.ancestors().skip(1).any(|directory| new_directory_set.contains(directory)) { continue; }
            self.cli_add_existing_file(control, &current, &file, request, cli_version, disconnected)
                .context("部分新资料可能已登记，请检查后重试")?;
            current = advance(&current)?;
        }
        control.read_scoped(&current, |_, _| Ok(()))
    }

    pub(crate) fn cli_folder_action(&self, control: &Control, caller: &Scope, requested: &Path,
        restore: bool, request: &str, cli_version: u64, extensions: Option<&[String]>,
        disconnected: &tokio_util::sync::CancellationToken) -> Result<(String, String)> {
        self.folder_action(control, caller, requested, restore, request, Some(cli_version), None, extensions, disconnected)
    }

    fn folder_action(&self, control: &Control, caller: &Scope, requested: &Path,
        restore: bool, request: &str, cli_version: Option<u64>, expected: Option<&str>,
        extensions: Option<&[String]>, disconnected: &tokio_util::sync::CancellationToken) -> Result<(String, String)> {
        let service = self.service(control, caller)?;
        let verified = if restore {
            let files = control.read_scoped(caller, |db, scope| {
                if disconnected.is_cancelled() || cli_version.is_some_and(|version| service.cli.access_version() != version || !service.cli.access().enabled) {
                    return Err(control::stale());
                }
                let tree = Tree::load(db, scope)?;
                let base = service.data_dir.join("web-library");
                let folder = tree.folders.values().find_map(|item| {
                    tree.path(&base, &item.id).ok().filter(|path| path == requested).map(|_| item.id.clone())
                }).ok_or_else(control::denied)?;
                if expected.is_some_and(|id| id != folder.as_str()) { return Err(control::stale()); }
                let descendants = Self::managed_subtree(&tree, &folder)?;
                let path = tree.path(&base, &folder)?;
                checked_directory(&path)?;
                let index = service.store.connection();
                let mut query = index.prepare("SELECT id,folder_id,name,path,sha256,revision FROM managed_files WHERE state='active'")?;
                let files = query.query_map([], managed_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
                let files: Vec<_> = files.into_iter().filter(|file| descendants.contains(&file.folder_id)).collect();
                for file in &files { validate_file(&tree, &base, file, 3)?; }
                Ok(files)
            })?;
            let check = || control.read_scoped(caller, |_, _| {
                if disconnected.is_cancelled() || cli_version.is_some_and(|version| service.cli.access_version() != version || !service.cli.access().enabled) {
                    return Err(control::stale());
                }
                Ok(())
            });
            let mut verified = HashMap::new();
            for file in files {
                let (sha, metadata) = checksum_prepositioned(&file.path, disconnected, &check)?;
                if sha != file.sha256 { return Err(control::conflict()); }
                verified.insert(file.id.clone(), (file, metadata));
            }
            Some(verified)
        } else { None };
        let operation = control::id();
        let staging = service.data_dir.join(".staging");
        if extensions.is_some() { fs::create_dir_all(&staging)?; checked_directory(&staging)?; }
        let backup = staging.join(format!("{}-{operation}.folder-action-backup", caller.member_id));
        let mut made_backup = false;
        let plan = control.write_scoped(caller, |db, scope| {
            if disconnected.is_cancelled() || cli_version.is_some_and(|version| service.cli.access_version() != version || !service.cli.access().enabled) {
                return Err(control::stale());
            }
            let tree = Tree::load(db, scope)?;
            let base = service.data_dir.join("web-library");
            let folder = tree.folders.values().find_map(|item| {
                tree.path(&base, &item.id).ok().filter(|path| path == requested).map(|_| item.id.clone())
            }).ok_or_else(control::denied)?;
            if expected.is_some_and(|id| id != folder.as_str()) { return Err(control::stale()); }
            Self::managed_subtree(&tree, &folder)?;
            let path = tree.path(&base, &folder)?;
            let identity = deletion_directory_identity(&path)?;
            let root = service.store.roots()?.into_iter().find(|root| path.starts_with(&root.path))
                .ok_or_else(control::denied)?;
            let text = store::path_text(&path)?;
            let exclusions = service.store.excluded_directories()?;
            let excluded = exclusions.iter().any(|item| item == &text);
            if exclusions.iter().any(|item| item != &text && path.starts_with(item)) { return Err(control::denied()); }
            let action = if restore {
                if !excluded && cli_version.is_none() { return Err(control::denied()); }
                if excluded { "restore" } else { "reindex" }
            } else {
                if excluded { return Err(control::denied()); }
                "remove"
            };
            let audit_action = match (action, cli_version.is_some()) {
                ("reindex", true) => "cli_folder_reindexed", ("restore", true) => "cli_folder_restored",
                ("remove", true) => "cli_folder_removed", ("restore", false) => "folder_restored",
                ("remove", false) => "folder_removed", _ => return Err(control::invalid()),
            };
            let (old_rules, new_rules) = if let Some(extensions) = extensions {
                if matches!(root.status.as_str(), "pending" | "indexing") {
                    anyhow::bail!("此文件夹正在索引，请完成后再修改索引设置");
                }
                let options = cli_folder_options(&service, Path::new(&root.path), &path, extensions)?;
                let rules = path.join(".sagignore");
                let old = match rules.symlink_metadata() {
                    Ok(_) => {
                        ensure!(rules.canonicalize()? == rules, "规则文件路径无效");
                        let sha = checksum(&rules)?;
                        fs::hard_link(&rules, &backup)?;
                        made_backup = true;
                        Some(sha)
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                (old, Some(store::hash(crate::folder_index::render(&path, &options)?.as_bytes())))
            } else { (None, None) };
            db.execute("INSERT INTO enterprise_folder_action_intents(tenant_id,member_id,operation_id,folder_id,path,identity,action,audit_action,request_id,rules_used,old_rules_sha256,new_rules_sha256) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                params![scope.tenant_id,scope.member_id,operation,folder,text,identity,action,audit_action,request,
                    i64::from(extensions.is_some()),old_rules,new_rules])?;
            Ok(FolderActionPlan { folder, path, root:root.path, identity, action, audit_action, old_rules, new_rules })
        });
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                if made_backup { let _ = fs::remove_file(&backup); }
                return Err(error);
            }
        };
        test_file_publish_crash("folder_action_after_intent");
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            if disconnected.is_cancelled() || cli_version.is_some_and(|version| service.cli.access_version() != version || !service.cli.access().enabled) {
                return Err(control::stale());
            }
            let tree = Tree::load(db, scope)?;
            let base = service.data_dir.join("web-library");
            let descendants = Self::managed_subtree(&tree, &plan.folder)?;
            let path = tree.path(&base, &plan.folder)?;
            if path != plan.path || deletion_directory_identity(&path)? != plan.identity { return Err(control::conflict()); }
            let root = service.store.roots()?.into_iter().find(|root| path.starts_with(&root.path))
                .ok_or_else(control::denied)?;
            if root.path != plan.root { return Err(control::stale()); }
            let text = store::path_text(&path)?;
            let exclusions = service.store.excluded_directories()?;
            let excluded = exclusions.iter().any(|item| item == &text);
            if exclusions.iter().any(|item| item != &text && path.starts_with(item))
                || excluded != (plan.action == "restore") { return Err(control::stale()); }
            if restore {
                let files = {
                    let index = service.store.connection();
                    let mut query = index.prepare("SELECT id,folder_id,name,path,sha256,revision FROM managed_files WHERE state='active'")?;
                    let files = query.query_map([], managed_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
                    files
                };
                let files: Vec<_> = files.into_iter().filter(|file| descendants.contains(&file.folder_id)).collect();
                let verified = verified.as_ref().ok_or_else(control::stale)?;
                if files.len() != verified.len() { return Err(control::stale()); }
                for file in files {
                    validate_file(&tree, &base, &file, 3)?;
                    let (previous, metadata) = verified.get(&file.id).ok_or_else(control::stale)?;
                    if file.folder_id != previous.folder_id || file.name != previous.name || file.path != previous.path
                        || file.sha256 != previous.sha256 || file.revision != previous.revision { return Err(control::stale()); }
                    unchanged_prepositioned(&file.path, metadata)?;
                }
                if let Some(extensions) = extensions {
                    if matches!(root.status.as_str(), "pending" | "indexing") {
                        anyhow::bail!("此文件夹正在索引，请完成后再修改索引设置");
                    }
                    let options = cli_folder_options(&service, Path::new(&root.path), &path, extensions)?;
                    let rules = path.join(".sagignore");
                    let old = match rules.symlink_metadata() {
                        Ok(_) => { ensure!(rules.canonicalize()? == rules, "规则文件路径无效"); Some(checksum(&rules)?) }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                        Err(error) => return Err(error.into()),
                    };
                    if old != plan.old_rules || Some(store::hash(crate::folder_index::render(&path, &options)?.as_bytes())) != plan.new_rules {
                        return Err(control::conflict());
                    }
                    cli_write_folder_options(&service, Path::new(&root.path), &path, extensions)?;
                    ensure!(Some(checksum(&rules)?) == plan.new_rules, "索引规则已被外部修改");
                    test_file_publish_crash("folder_action_after_rules");
                }
                if excluded { service.store.add_root(&path)?; }
                else {
                    service.store.connection().execute("INSERT INTO enterprise_maintenance_commits(operation_id,action) VALUES(?,'folder_reindex')", [&operation])?;
                }
            } else if Path::new(&root.path) == path { service.store.exclude_enterprise_root(&path)?; }
            else { service.store.remove_path(&path)?; }
            test_file_publish_crash("folder_action_after_tenant_commit");
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request, plan.audit_action, &plan.folder)?;
            ensure!(db.execute("DELETE FROM enterprise_folder_action_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "目录操作记录无效");
            Ok(())
        });
        if let Err(error) = result {
            let committed = (|| -> Result<bool> {
                let db = service.store.connection();
                let excluded: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM root_exclusions WHERE path=?)",
                    [store::path_text(&plan.path)?], |row| row.get(0))?;
                Ok(match plan.action {
                    "remove" => excluded,
                    "restore" => !excluded,
                    "reindex" => db.query_row("SELECT EXISTS(SELECT 1 FROM enterprise_maintenance_commits WHERE operation_id=? AND action='folder_reindex')",
                        [&operation], |row| row.get(0))?,
                    _ => false,
                })
            })().unwrap_or(false);
            match recover_file_intents(control, Some(&caller.tenant_id)) {
                Ok(()) => {
                    let _ = service.scan.send(IndexRequest::SyncWatches);
                    if committed { return Ok((plan.folder, plan.root)); }
                    if restore { let _ = indexer::queue_scan(&service.store, &service.scan, plan.root.clone()); }
                    return Err(error);
                }
                Err(recovery) => {
                    eprintln!("目录操作待恢复：{recovery:#}");
                    return Err(control::Rejected(503, "folder_action_recovery_required", "目录操作未完成，请联系部署者检查并重启服务以完成恢复").into());
                }
            }
        }
        test_file_publish_crash("folder_action_after_control_commit");
        if made_backup && backup.exists() { fs::remove_file(&backup)?; }
        if plan.action == "reindex" {
            if let Err(error) = service.store.connection().execute("DELETE FROM enterprise_maintenance_commits WHERE operation_id=?", [&operation]) {
                eprintln!("目录恢复标记清理失败：{error}");
            }
        }
        service.scan.send(IndexRequest::SyncWatches)?;
        Ok((plan.folder, plan.root))
    }

    pub(crate) fn restore_folder(&self, control: &Control, caller: &Scope, folder: &str, request: &str,
        disconnected: &tokio_util::sync::CancellationToken) -> Result<()> {
        let service = self.service(control, caller)?;
        let path = self.managed_folder_path(control, caller, folder)?;
        let (_, root) = self.folder_action(control, caller, &path, true, request, None, Some(folder), None, disconnected)?;
        indexer::queue_scan(&service.store, &service.scan, root)?;
        Ok(())
    }

    pub(crate) fn removed_folders(&self, control: &Control, caller: &Scope) -> Result<Vec<RemovedFolderView>> {
        let service = self.service(control, caller)?;
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            let base = service.data_dir.join("web-library");
            let excluded: HashSet<_> = service.store.excluded_directories()?.into_iter().collect();
            let mut result = Vec::new();
            for folder in tree.folders.values() {
                if !excluded.contains(&store::path_text(&tree.path(&base, &folder.id)?)?) { continue; }
                match Self::managed_subtree(&tree, &folder.id) {
                    Ok(_) => {},
                    Err(error) if error.downcast_ref::<control::Rejected>().is_some() => continue,
                    Err(error) => return Err(error),
                }
                let mut names = Vec::new();
                for item in tree.lineage(&folder.id)? {
                    if tree.level(&item.id)? >= 1 { names.push(item.name.clone()); } else { names.clear(); }
                }
                result.push(RemovedFolderView { id:folder.id.clone(), path:format!("/{}", names.join("/")) });
            }
            result.sort_by(|a,b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
            let mut seen = HashSet::new();
            for item in &mut result {
                let base = item.path.clone();
                let mut counter = 0;
                while !seen.insert(item.path.clone()) {
                    counter += 1;
                    item.path = format!("{} ({}, {})", base, item.id, counter);
                }
            }
            Ok(result)
        })
    }

    pub(crate) fn files(
        &self,
        control: &Control,
        caller: &Scope,
        folder: &str,
        removed: bool,
    ) -> Result<Vec<FileView>> {
        let service = self.service(control, caller)?;
        let (_, access) = self.search_access(control, caller)?;
        let dependencies = note_dependencies(&service.store)?;
        let mut visible: HashMap<_,_> = access.files.values().map(|file|(file.id.clone(),file.clone())).collect();
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            tree.permit(folder, if removed { 2 } else { 1 })?;
            if service.store.is_excluded(&tree.path(&service.data_dir.join("web-library"), folder)?)? {
                return Err(control::missing());
            }
            let files = {
                let db = service.store.connection();
                let mut stmt = db.prepare(
                    "SELECT id,folder_id,name,path,sha256,revision FROM managed_files
                    WHERE folder_id=? AND state='active' ORDER BY name,id",
                )?;
                let files = stmt
                    .query_map([folder], managed_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                files
            };
            let mut views = Vec::new();
            let root = service.data_dir.join("web-library");
            for file in files {
                if validate_file(&tree, &root, &file, 1).is_err()
                    || service.store.is_excluded(&file.path)? != removed
                {
                    continue;
                }
                visible.insert(file.id.clone(),file.clone());
                if !note_visible(&file.id, &visible, &dependencies, &service.store, &mut HashSet::new(), &mut HashMap::new())? {
                    visible.remove(&file.id);
                    continue;
                }
                if removed { visible.remove(&file.id); }
                views.push(FileView {
                    indexed: !removed && indexed_document(&service.store, &file)?.is_some(),
                    id: file.id,
                    folder_id: file.folder_id,
                    name: file.name,
                    revision: file.revision,
                });
            }
            Ok(views)
        })
    }

    pub(crate) fn removed_files(&self, control: &Control, caller: &Scope) -> Result<Vec<FileView>> {
        let (service, access) = self.search_access(control, caller)?;
        let dependencies = note_dependencies(&service.store)?;
        let mut visible: HashMap<_,_> = access.files.values().map(|file|(file.id.clone(),file.clone())).collect();
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            let removed: HashSet<_> = service.store.excluded_directories()?.into_iter().collect();
            let files = {
                let db = service.store.connection();
                let mut stmt = db.prepare("SELECT id,folder_id,name,path,sha256,revision FROM managed_files WHERE state='active' ORDER BY name,id")?;
                let files = stmt.query_map([], managed_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
                files
            };
            let root = service.data_dir.join("web-library");
            let mut views = Vec::new();
            for file in files {
                if !removed.contains(&store::path_text(&file.path)?) || validate_file(&tree, &root, &file, 2).is_err()
                    || service.store.is_excluded(file.path.parent().ok_or_else(control::missing)?)? {
                    continue;
                }
                visible.insert(file.id.clone(), file.clone());
                let allowed = note_visible(&file.id, &visible, &dependencies, &service.store, &mut HashSet::new(), &mut HashMap::new())?;
                visible.remove(&file.id);
                if allowed {
                    views.push(FileView { id:file.id, folder_id:file.folder_id, name:file.name, revision:file.revision, indexed:false });
                }
            }
            Ok(views)
        })
    }

    pub(crate) fn authorized_file(
        &self,
        control: &Control,
        caller: &Scope,
        id: &str,
    ) -> Result<(Arc<Service>, ManagedFile)> {
        let (service, access) = self.search_access(control, caller)?;
        let file = access.files.values().find(|file| file.id == id).cloned().ok_or_else(control::missing)?;
        if checksum(&file.path)? != file.sha256 {
            return Err(control::conflict());
        }
        control.read_scoped(caller, |_, _| Ok(()))?;
        Ok((service, file))
    }

    pub(crate) fn save_converted_document(
        &self, control: &Control, caller: &Scope, id: &str, revision: i64,
        expected_hash: &str, body: &str, request: &str,
        disconnected: &tokio_util::sync::CancellationToken,
    ) -> Result<sag_protocol::types::Document> {
        let (service, original) = self.authorized_file(control, caller, id)?;
        if original.revision != revision { return Err(control::conflict()); }
        let document = service.store.document(&original.path)?;
        if document.source_path.as_deref() != Some(store::path_text(&original.path)?.as_str())
            || document.hash != expected_hash {
            return Err(control::conflict());
        }
        let output = PathBuf::from(&document.path);
        let check = || control.read_scoped(caller, |_, _| {
            if disconnected.is_cancelled() { return Err(control::stale()); }
            Ok(())
        });
        let (source_hash, source_metadata) = checksum_prepositioned(&original.path, disconnected, &check)?;
        let (output_hash, output_metadata) = checksum_prepositioned(&output, disconnected, &check)?;
        if source_hash != original.sha256 || output_hash != expected_hash { return Err(control::conflict()); }
        let raw_output = fs::read(&output)?;
        if store::hash(&raw_output) != expected_hash { return Err(control::conflict()); }
        let decoded = crate::document_text::decode(&raw_output)?;
        let new_sha = if decoded.body == body { expected_hash.to_owned() }
            else { store::hash(&crate::document_text::encode_edited(&decoded, body)?) };
        let operation = control::id();
        let staging = service.data_dir.join(".staging");
        fs::create_dir_all(&staging)?;
        checked_directory(&staging)?;
        let backup = staging.join(format!("{}-{operation}.converted-backup", caller.member_id));
        let check_current = |db: &Connection, scope: &Scope| -> Result<()> {
            if disconnected.is_cancelled() { return Err(control::stale()); }
            let tree = Tree::load(db, scope)?;
            let current = file(&service.store.connection(), id)?;
            if current.revision != revision || current.sha256 != original.sha256 || current.path != original.path
                || current.folder_id != original.folder_id {
                return Err(control::conflict());
            }
            validate_file(&tree, &service.data_dir.join("web-library"), &current, 2)?;
            if service.store.is_excluded(&current.path)? { return Err(control::missing()); }
            unchanged_prepositioned(&current.path, &source_metadata)?;
            unchanged_prepositioned(&output, &output_metadata)?;
            let valid: bool = service.store.connection().query_row(
                "SELECT EXISTS(SELECT 1 FROM conversions WHERE source=? AND output=? AND output_hash=?
                 AND valid=1 AND substr(source_hash,-64)=?)",
                params![store::path_text(&current.path)?,store::path_text(&output)?,expected_hash,current.sha256],
                |row| row.get(0),
            )?;
            if !valid { return Err(control::conflict()); }
            Ok(())
        };
        control.write_scoped(caller, |db, scope| {
            check_current(db, scope)?;
            db.execute("INSERT INTO enterprise_conversion_intents(tenant_id,member_id,operation_id,file_id,revision,
                source_sha256,output,output_sha256,new_sha256,request_id) VALUES(?,?,?,?,?,?,?,?,?,?)",
                params![scope.tenant_id,scope.member_id,operation,id,revision,original.sha256,
                    store::path_text(&output)?,expected_hash,new_sha,request])?;
            Ok(())
        })?;
        test_file_publish_crash("conversion_after_intent");
        let mut published = false;
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            check_current(db, scope)?;
            fs::hard_link(&output, &backup)?;
            let saved = service.store.save_document(&output, body, Some(expected_hash))?;
            test_file_publish_crash("conversion_after_file");
            if saved.hash != new_sha { return Err(control::conflict()); }
            if saved.hash != expected_hash {
                let mut connection = service.store.connection();
                let tx = connection.transaction()?;
                if tx.execute("UPDATE conversions SET output_hash=? WHERE source=? AND output=? AND output_hash=? AND valid=1",
                    params![saved.hash,store::path_text(&original.path)?,store::path_text(&output)?,expected_hash])? != 1
                    || tx.execute("UPDATE managed_files SET revision=revision+1 WHERE id=? AND revision=? AND sha256=? AND state='active'",
                        params![id,revision,original.sha256])? != 1 {
                    return Err(control::conflict());
                }
                tx.commit()?;
                published = true;
                test_file_publish_crash("conversion_after_tenant_commit");
                control::bump_acl(db, &scope.tenant_id)?;
                control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request,
                    "converted_document_saved", id)?;
            }
            ensure!(db.execute("DELETE FROM enterprise_conversion_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "转换稿操作记录无效");
            Ok(saved)
        });
        let mut saved = match result {
            Ok(saved) => saved,
            Err(error) => {
                match recover_file_intents(control, Some(&caller.tenant_id)) {
                    Ok(()) if published => { queue_file(&service, &original.path)?; }
                    Ok(()) => {}
                    Err(recovery) => eprintln!("转换稿操作待恢复：{recovery:#}"),
                }
                return Err(error);
            }
        };
        test_file_publish_crash("conversion_after_control_commit");
        if backup.exists() { fs::remove_file(backup)?; }
        queue_file(&service, &original.path)?;
        saved.name = original.name;
        Ok(saved)
    }

    pub(crate) fn search_access(
        &self,
        control: &Control,
        caller: &Scope,
    ) -> Result<(Arc<Service>, SearchAccess)> {
        let service = self.service(control, caller)?;
        let (tree, grants, policy) = control.read_scoped(caller, |db, scope| {
            let tree=Tree::load(db,scope)?;
            let grants = if let Some(key_id) = &scope.api_key_id {
                let mut query = db.prepare("SELECT folder_id FROM enterprise_api_key_folders WHERE key_id=? AND tenant_id=?")?;
                let ids = query.query_map(params![key_id,scope.tenant_id],|row|row.get::<_,String>(0))?
                    .collect::<rusqlite::Result<HashSet<_>>>()?;
                if ids.is_empty() { return Err(control::denied()); }
                Some(ids)
            } else { None };
            Ok((tree, grants, DownloadPolicy::load(db, &scope.tenant_id)?))
        })?;
        let root = service.data_dir.join("web-library");
        let in_grant = |folder: &str| -> Result<bool> {
            let Some(grants) = &grants else { return Ok(true) };
            Ok(tree.lineage(folder)?.iter().any(|ancestor| grants.contains(&ancestor.id)))
        };
        let mut access = SearchAccess::default();
        let mut permitted_paths = HashMap::new();
        for folder in tree.folders.values() {
            let level = tree.level(&folder.id)?;
            if level < 1 || !in_grant(&folder.id)? { continue; }
            if !policy.allows(level) { access.restricted_folders.insert(folder.id.clone()); }
            let path = tree.path(&root, &folder.id)?;
            if path.canonicalize().ok().as_ref() == Some(&path) && !service.store.is_excluded(&path)? {
                let name = store::path_text(&path)?;
                access.names.insert(name.clone(), folder.name.clone());
                access.folders.insert(name, folder.id.clone());
            }
            permitted_paths.insert(folder.id.as_str(), path);
        }
        Self::collect_files(&service,&permitted_paths,&mut access,false)?;
        // The filesystem and index scan runs without the control lock. Publish only
        // if the caller's scope and tenant ACL generation still match the snapshot.
        control.read_scoped(caller, |_, _| Ok(()))?;
        Ok((service, access))
    }

    fn collect_files(service:&Service, permitted_paths:&HashMap<&str,PathBuf>, access:&mut SearchAccess, shared:bool)->Result<()> {
        let permitted_ids = serde_json::to_string(&permitted_paths.keys().collect::<Vec<_>>())?;
        let indexed_files = {
            let index = service.store.connection();
            let mut stmt = index.prepare_cached(
                "SELECT f.id,f.folder_id,f.name,f.path,f.sha256,f.revision,d.path,d.hash
                 FROM managed_files f
                 LEFT JOIN documents d ON d.id=(
                     SELECT idx.id FROM enterprise_documents e JOIN documents idx ON idx.id=e.document_id
                     WHERE e.file_id=f.id AND e.revision=f.revision
                       AND ((idx.path=f.path AND idx.hash=f.sha256) OR EXISTS (
                           SELECT 1 FROM conversions c WHERE c.output=idx.path AND c.output_hash=idx.hash
                           AND c.source=f.path AND substr(c.source_hash,-64)=f.sha256 AND c.valid=1))
                     LIMIT 1)
                 WHERE f.state='active' AND f.folder_id IN (SELECT value FROM json_each(?1))
                 AND NOT EXISTS (
                     SELECT 1 FROM root_exclusions e
                     WHERE e.path=f.path OR instr(f.path,e.path || ?2)=1 OR EXISTS (
                         SELECT 1 FROM conversions c WHERE c.output=f.path
                         AND (e.path=c.source OR instr(c.source,e.path || ?2)=1)))",
            )?;
            let rows = stmt.query_map(params![permitted_ids, std::path::MAIN_SEPARATOR.to_string()], |row| {
                let document = row.get::<_, Option<String>>(6)?
                    .map(|path| row.get(7).map(|hash| (path, hash)))
                    .transpose()?;
                Ok((managed_row(row)?, document))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let private_paths = service.store.private_attachment_paths().collect::<Vec<_>>();
        let mut visible = HashMap::new();
        let mut indexed = HashMap::new();
        for (file, document) in indexed_files {
            let Some(folder) = permitted_paths.get(file.folder_id.as_str()) else { continue };
            if validate_file_location(folder, &file).is_err() ||
                private_paths.iter().any(|path| file.path.starts_with(path)) {
                continue;
            }
            if let Some(document) = document {
                indexed.insert(file.id.clone(), document);
            }
            visible.insert(file.id.clone(), file);
        }
        let dependencies = note_dependencies(&service.store)?;
        let mut checked = HashMap::new();
        for file in visible.values() {
            if shared && (dependencies.contains_key(&file.id) || shared::note(&file.path)
                || indexed.get(&file.id).is_some_and(|(path,_)|shared::note(Path::new(path)))) {continue;}
            if !note_visible(&file.id, &visible, &dependencies, &service.store, &mut HashSet::new(), &mut checked)? { continue; }
            let path = store::path_text(&file.path)?;
            access.names.insert(path.clone(), file.name.clone());
            if let Some((document, hash)) = indexed.remove(&file.id) {
                access.indexed.push(document.clone());
                access.documents.insert(document, path.clone());
                access.document_hashes.insert(file.id.clone(), hash);
            }
            access.files.insert(path, file.clone());
        }
        access.indexed.sort();
        Ok(())
    }

    pub(crate) fn chat(
        &self,
        control: &Control,
        caller: &Scope,
        service: &Service,
        access: &SearchAccess,
        id: &str,
    ) -> Result<StoredChat> {
        self.chat_record(control, caller, service, access, id, false)
    }

    pub(crate) fn chat_record(
        &self,
        control: &Control,
        caller: &Scope,
        service: &Service,
        access: &SearchAccess,
        id: &str,
        include_deleted: bool,
    ) -> Result<StoredChat> {
        control.read_scoped(caller,|db,scope| {
            let (title,updated,messages,sources,version,deleted):(String,i64,String,String,i64,bool)=service.store.connection()
                .query_row("SELECT c.title,c.updated,c.messages,e.sources,e.version,c.deleted FROM enterprise_conversations e
                    JOIN conversations c ON c.id=e.id WHERE e.id=? AND e.member_id=? AND (c.deleted=0 OR ?3)",
                    params![id,scope.member_id,include_deleted],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))
                .optional()?.ok_or_else(control::missing)?;
            let messages:Vec<sag_protocol::types::Message>=serde_json::from_str(&messages)?;
            let sources:Vec<Vec<SourceRevision>>=serde_json::from_str(&sources)?;
            if messages.len()!=sources.len() || sources.iter().flatten().any(|source|!access.has_source(source)) {
                return Err(control::missing());
            }
            access.check_history(db,scope,&sources)?;
            Ok(StoredChat {conversation:sag_protocol::types::Conversation{id:id.into(),title,updated,messages,deleted},
                sources,version:Some(version)})
        })
    }

    pub(crate) fn chats(&self, control: &Control, caller: &Scope) -> Result<Vec<(String, String)>> {
        let (service, access) = self.browser_access(control, caller)?;
        control.read_scoped(caller,|control_db,scope| {
            let db=service.store.connection();
            let mut stmt=db.prepare("SELECT c.id,c.title,e.sources FROM enterprise_conversations e
                JOIN conversations c ON c.id=e.id WHERE e.member_id=? AND c.deleted=0 ORDER BY c.updated DESC")?;
            let chats=stmt.query_map([&scope.member_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);
            drop(db);
            Ok(chats.into_iter().filter_map(|(id,title,sources)| {
                let sources:Vec<Vec<SourceRevision>>=serde_json::from_str(&sources).ok()?;
                access.check_history(control_db,scope,&sources).ok()?;
                sources.iter().flatten().all(|source|access.has_source(source)).then_some((id,title))
            }).collect())
        })
    }

    pub(crate) fn save_chat(
        &self,
        control: &Control,
        caller: &Scope,
        service: &Service,
        access: &SearchAccess,
        chat: &StoredChat,
        request: &str,
    ) -> Result<()> {
        control.write_scoped(caller, |db, scope| {
            if chat
                .sources
                .iter()
                .flatten()
                .any(|source| !access.has_source(source))
            {
                return Err(control::stale());
            }
            access.check_history(db,scope,&chat.sources)?;
            let conversation = &chat.conversation;
            let mut connection = service.store.connection();
            let tx = connection.transaction()?;
            if let Some(version) = chat.version {
                if tx.execute(
                    "UPDATE enterprise_conversations SET sources=?,version=version+1
                    WHERE id=? AND member_id=? AND version=?",
                    params![
                        serde_json::to_string(&chat.sources)?,
                        conversation.id,
                        scope.member_id,
                        version
                    ],
                )? != 1
                {
                    return Err(control::stale());
                }
                if tx.execute(
                    "UPDATE conversations SET messages=?,updated=?,title=?,deleted=? WHERE id=?",
                    params![
                        serde_json::to_string(&conversation.messages)?,
                        store::now(),
                        conversation.title,
                        conversation.deleted,
                        conversation.id
                    ],
                )? != 1
                {
                    return Err(control::stale());
                }
            } else {
                tx.execute(
                    "INSERT INTO conversations VALUES(?,?,?,?,0)",
                    params![
                        conversation.id,
                        conversation.title,
                        serde_json::to_string(&conversation.messages)?,
                        store::now()
                    ],
                )?;
                tx.execute(
                    "INSERT INTO enterprise_conversations VALUES(?,?,?,1)",
                    params![
                        conversation.id,
                        scope.member_id,
                        serde_json::to_string(&chat.sources)?
                    ],
                )?;
            }
            control::audit(
                db,
                Some(&scope.tenant_id),
                Some(&scope.member_id),
                request,
                "answer_saved",
                &conversation.id,
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub(crate) fn member_photos(
        &self,
        control: &Control,
        caller: &Scope,
        service: &Service,
    ) -> Result<PathBuf> {
        control.read_scoped(caller, |_, scope| {
            Uuid::parse_str(&scope.member_id)?;
            let parent = service.data_dir.join("member-data");
            mode::create_directory(&parent)?;
            checked_directory(&parent)?;
            let path = parent.join(&scope.member_id);
            mode::create_directory(&path)?;
            checked_directory(&path)?;
            let photos = path.join(sag_protocol::photo::ATTACHMENT_DIRECTORY);
            if photos.try_exists()? {
                checked_directory(&photos)?;
            }
            Ok(path)
        })
    }

    pub(crate) fn check_photo(
        &self,
        control: &Control,
        caller: &Scope,
        service: &Service,
        id: &str,
        conversation: Option<&StoredChat>,
    ) -> Result<()> {
        control.read_scoped(caller,|_,scope| {
            if let Some(chat)=conversation {
                if chat.conversation.messages.iter().any(|turn|turn.images.iter().any(|image|image.id==id)) { return Ok(()); }
            }
            let used:bool=service.store.connection().query_row("SELECT EXISTS(SELECT 1 FROM enterprise_conversations e
                JOIN conversations c ON c.id=e.id, json_each(c.messages) turn, json_each(turn.value,'$.images') photos
                WHERE e.member_id=? AND json_extract(photos.value,'$.id')=?)",params![scope.member_id,id],|row|row.get(0))?;
            if used { return Err(control::missing()); }
            Ok(())
        })
    }

    pub(crate) fn draft(
        &self,
        control: &Control,
        caller: &Scope,
        input: Option<QuestionDraft>,
    ) -> Result<QuestionDraft> {
        let service = self.service(control, caller)?;
        let photos = self
            .member_photos(control, caller, &service)?
            .join(sag_protocol::photo::ATTACHMENT_DIRECTORY);
        let key = format!("enterprise-question:{}", caller.member_id);
        if let Some(draft) = input {
            control.write_scoped(caller, |_, _| {
                if draft.question.chars().count() > 2000
                    || draft.images.len() > 4
                    || draft.images.iter().any(|id| {
                        !crate::chat_image::valid_id(id)
                            || !photos
                                .join(id)
                                .symlink_metadata()
                                .is_ok_and(|meta| meta.is_file())
                    })
                {
                    return Err(control::invalid());
                }
                if draft.question.is_empty() && draft.images.is_empty() {
                    service.store.delete_draft(&key)?;
                } else {
                    service.store.put_draft(&sag_protocol::types::Draft {
                        path: key,
                        name: String::new(),
                        body: serde_json::to_string(&draft)?,
                        hash: String::new(),
                        is_new: true,
                    })?;
                }
                Ok(draft)
            })
        } else {
            control.read_scoped(caller, |_, _| {
                let record: Option<String> = service
                    .store
                    .connection()
                    .query_row("SELECT value FROM drafts WHERE path=?", [&key], |row| {
                        row.get(0)
                    })
                    .optional()?;
                let Some(record) = record else {
                    return Ok(QuestionDraft::default());
                };
                let saved: sag_protocol::types::Draft = serde_json::from_str(&record)?;
                serde_json::from_str(&saved.body).map_err(Into::into)
            })
        }
    }

    pub(crate) fn staging(
        &self,
        control: &Control,
        caller: &Scope,
        folder: &str,
    ) -> Result<tempfile::NamedTempFile> {
        let service = self.service(control, caller)?;
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            tree.permit(folder, 2)?;
            if service.store.is_excluded(&tree.path(&service.data_dir.join("web-library"), folder)?)? {
                return Err(control::missing());
            }
            Ok(())
        })?;
        let path = service.data_dir.join(".staging");
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        checked_directory(&path)?;
        Ok(tempfile::NamedTempFile::new_in(path)?)
    }

    pub(crate) fn resume_job(&self,control:&Control,caller:&Scope,input:control::jobs::Resume,request:&str)->Result<serde_json::Value>{
        let service=self.service(control,caller)?;
        control.write_scoped(caller,|db,scope|{
            control::jobs::resume(db,scope,&input,request,|destination,source,lan|{
                let tree=Tree::load(db,scope)?;
                let check=|folder:&str,level|->Result<()> {
                    tree.permit(folder,level).map_err(|_|control::denied())?;
                    let path=tree.path(&service.data_dir.join("web-library"),folder)?;
                    checked_directory(&path).map_err(|_|control::denied())?;
                    if service.store.is_excluded(&path)?{return Err(control::denied())}
                    Ok(())
                };
                check(destination,2)?;
                if let Some(folder)=source {check(folder,1)?}
                else {crate::online_import::validate_resume(&service,&input.job_id,lan).map_err(|_|control::denied())?;}
                Ok(())
            })
        })
    }

    pub(crate) fn writable_folder(&self, control: &Control, caller: &Scope, folder: &str) -> Result<PathBuf> {
        let service = self.service(control, caller)?;
        control.read_scoped(caller, |db, scope| {
            let tree = Tree::load(db, scope)?;
            tree.permit(folder, 2)?;
            let path = tree.path(&service.data_dir.join("web-library"), folder)?;
            checked_directory(&path)?;
            if service.store.is_excluded(&path)? { return Err(control::missing()); }
            Ok(path)
        })
    }

    pub(crate) fn upload(
        &self,
        control: &Control,
        caller: &Scope,
        input: Upload,
        staged: tempfile::NamedTempFile,
        request: &str,
    ) -> Result<FileView> {
        self.upload_with_dependencies(control, caller, input, staged, request, None)
    }

    pub(crate) fn upload_note(
        &self,
        control: &Control,
        caller: &Scope,
        input: Upload,
        staged: tempfile::NamedTempFile,
        request: &str,
        dependencies: Vec<SourceRevision>,
    ) -> Result<FileView> {
        if input.replace.is_some() { return Err(control::invalid()); }
        self.upload_with_dependencies(control, caller, input, staged, request, Some(dependencies))
    }

    fn upload_with_dependencies(
        &self,
        control: &Control,
        caller: &Scope,
        input: Upload,
        staged: tempfile::NamedTempFile,
        request: &str,
        dependencies: Option<Vec<SourceRevision>>,
    ) -> Result<FileView> {
        let name = component(&input.name)?;
        let sha = checksum(staged.path())?;
        let signature = if let Some(dependencies) = &dependencies {
            store::hash(&serde_json::to_vec(&(&input, &sha, dependencies))?)
        } else {
            store::hash(&serde_json::to_vec(&(&input, &sha))?)
        };
        let operation = input.operation_id.to_string();
        let (service, access) = self.search_access(control, caller)?;
        if dependencies.as_ref().is_some_and(|sources| sources.iter().any(|source| !access.has_source(source))) {
            return Err(control::stale());
        }
        if let Some(replace) = &input.replace {
            if !access.files.values().any(|file| file.id == replace.file_id) {
                return Err(control::missing());
            }
        }
        let root = service.data_dir.join("web-library");
        let backup = service
            .data_dir
            .join(".staging")
            .join(format!("{}-{operation}.backup", caller.member_id));
        let mut intent_added = false;
        let mut published_path = None;
        // Persist the control-side intent before changing the tenant database or
        // publishing bytes. A restart can then distinguish a committed file
        // from an interrupted publication without guessing from filenames.
        let result = control.write_upload(caller, &operation, |db, scope| {
            let tree=Tree::load(db,scope)?;
            tree.permit(&input.folder_id,2)?;
            let directory=tree.path(&root,&input.folder_id)?;
            checked_directory(&directory)?;
            if service.store.is_excluded(&directory)? { return Err(control::missing()); }
            let path=directory.join(name);
            let connection=service.store.connection();
            let previous=connection.query_row("SELECT o.file_id,o.signature,o.revision,f.path,f.state,f.revision,f.sha256 FROM managed_operations o
                JOIN managed_files f ON f.id=o.file_id WHERE o.member_id=? AND o.operation_id=?",
                params![scope.member_id,operation],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,
                    r.get::<_,i64>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,
                    r.get::<_,i64>(5)?,r.get::<_,String>(6)?))).optional()?;
            let (id,revision)=if let Some((id,stored,revision,stored_path,state,current_revision,current_sha))=previous {
                if signature!=stored || Path::new(&stored_path)!=path { return Err(control::conflict()); }
                if state=="active" && current_revision==revision && current_sha==sha {
                    return Ok(((id, revision, path), false));
                }
                (id,revision)
            } else if let Some(replace)=&input.replace {
                let record=file(&connection,&replace.file_id)?;
                if record.revision!=replace.revision || record.path!=path || record.folder_id!=input.folder_id {
                    return Err(control::conflict());
                }
                validate_file(&tree,&root,&record,2)?;
                (record.id,record.revision+1)
            } else {
                if path.symlink_metadata().is_ok() || connection.query_row("SELECT EXISTS(SELECT 1 FROM managed_files WHERE path=? AND state<>'deleted')",
                    [store::path_text(&path)?],|r|r.get::<_,bool>(0))? { return Err(control::conflict()); }
                (control::id(),1)
            };
            drop(connection);
            db.execute("INSERT INTO enterprise_file_intents(tenant_id,member_id,operation_id,file_id,revision,sha256,request_id)
                VALUES(?,?,?,?,?,?,?)",params![scope.tenant_id,scope.member_id,operation,id,revision,sha,request])?;
            intent_added = true;
            Ok(((id, revision, path), true))
        }, |db, scope, (id, revision, path)| {
            let revision = *revision;
            test_file_publish_crash("after_intent");
            if dependencies.as_ref().is_some_and(|sources| sources.iter().any(|source| !access.has_source(source))) {
                return Err(control::stale());
            }
            let tree = Tree::load(db, scope)?;
            tree.permit(&input.folder_id, 2)?;
            let directory = tree.path(&root, &input.folder_id)?;
            checked_directory(&directory)?;
            if service.store.is_excluded(&directory)? { return Err(control::missing()); }
            ensure!(directory.join(name) == *path, "资料目录已更改");
            {
                let mut connection = service.store.connection();
                let tx = connection.transaction()?;
                let previous: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_operations WHERE member_id=? AND operation_id=?)",
                    params![scope.member_id,operation], |r| r.get(0))?;
                if !previous {
                    if input.replace.is_none() {
                        tx.execute("INSERT INTO managed_files(id,folder_id,name,path,sha256,revision,state,uploaded_by)
                            VALUES(?,?,?,?,?,1,'pending',?)",params![id,input.folder_id,name,store::path_text(&path)?,sha,scope.session.user_id])?;
                    }
                    tx.execute("INSERT INTO managed_operations VALUES(?,?,?,?,?)",
                        params![scope.member_id,operation,id,signature,revision])?;
                }
                tx.commit()?;
            }
            let record = service.store.connection().query_row(
                "SELECT revision,sha256,state FROM managed_files WHERE id=?",
                [id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )?;
            if record.2 == "active" && record.0 == revision && record.1 == sha { return Err(control::conflict()); }
            let removed = service.store.is_excluded(&path)?;
            if removed {
                let deleted: bool = service.store.connection().query_row(
                    "SELECT EXISTS(SELECT 1 FROM managed_files WHERE path=? AND state='deleted')",
                    [store::path_text(&path)?],
                    |r| r.get(0),
                )?;
                if input.replace.is_some() || !deleted {
                    return Err(control::conflict());
                }
            }
            if let Some(replace) = &input.replace {
                if record.2 != "active" || record.0 != replace.revision {
                    return Err(control::conflict());
                }
                if !path.symlink_metadata().is_ok_and(|meta| meta.is_file())
                    || path.canonicalize()? != *path
                {
                    return Err(control::missing());
                }
                if checksum(&path)? == record.1 {
                    if backup.exists() {
                        fs::remove_file(&backup)?;
                    }
                    fs::hard_link(&path, &backup)?;
                } else if !backup.is_file() || checksum(&backup)? != record.1 {
                    return Err(control::conflict());
                }
                staged.persist(&path).map_err(|error| error.error)?;
            } else {
                if record.2 != "pending" || record.1 != sha {
                    return Err(control::conflict());
                }
                match staged.persist_noclobber(&path) {
                    Ok(_) => {}
                    Err(error)
                        if error.error.kind() == io::ErrorKind::AlreadyExists
                            && path.symlink_metadata().is_ok_and(|meta| meta.is_file())
                            && checksum(&path)? == sha => {}
                    Err(error) => return Err(error.error.into()),
                }
                if removed {
                    service.store.restore_removed_file(&path)?;
                }
            }
            test_file_publish_crash("after_file");
            // A new file cannot invalidate access to an existing source.
            // A replacement must still invalidate snapshots of its old revision.
            if input.replace.is_some() {
                control::bump_acl(db, &scope.tenant_id)?;
            }
            control::audit(
                db,
                Some(&scope.tenant_id),
                Some(&scope.member_id),
                request,
                "file_published",
                id,
            )?;
            let mut connection = service.store.connection();
            let tx = connection.transaction()?;
            if let Some(sources) = &dependencies {
                tx.execute("INSERT INTO enterprise_note_dependencies(file_id,revision,sources) VALUES(?,?,?)",
                    params![id, revision, serde_json::to_string(sources)?])?;
            } else {
                // Editing a note never drops the restrictions inherited from its answer.
                tx.execute("UPDATE enterprise_note_dependencies SET revision=? WHERE file_id=?", params![revision, id])?;
            }
            tx.execute("UPDATE managed_files SET state='active',sha256=?,revision=? WHERE id=?", params![sha, revision, id])?;
            tx.commit()?;
            published_path = Some(path.clone());
            test_file_publish_crash("after_tenant_commit");
            if db.execute("DELETE FROM enterprise_file_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? != 1 { return Err(control::conflict()); }
            Ok(())
        });
        let ((id, revision, path), did_publish) = match result {
            Ok(record) => record,
            Err(error) => {
                if intent_added {
                    match recover_intents(control, Some(&caller.tenant_id), Some((&caller.member_id, &operation))) {
                        Ok(()) => {
                            if let Some(path) = published_path { queue_file(&service, &path)?; }
                        }
                        Err(recovery) => eprintln!("文件操作待恢复：{recovery:#}"),
                    }
                }
                return Err(error);
            }
        };
        if did_publish {
            test_file_publish_crash("after_control_commit");
            if backup.exists() {
                fs::remove_file(&backup)?;
            }
            queue_file(&service, &path)?;
        }
        Ok(FileView {
            id,
            folder_id: input.folder_id,
            name: name.to_owned(),
            revision,
            indexed: false,
        })
    }

    pub(crate) fn file_action(
        &self,
        control: &Control,
        caller: &Scope,
        id: &str,
        revision: Option<i64>,
        action: &str,
        request: &str,
    ) -> Result<()> {
        self.file_action_checked(control, caller, id, revision, action, request, None)
    }

    /// Remove an obsolete imported bundle file only while its managed revision
    /// and original bytes still match. The hard-link journal makes an interrupted
    /// deletion recoverable without replacing a member's newer file.
    pub(crate) fn delete_unmodified_artifact(&self, control: &Control, caller: &Scope,
        id: &str, revision: i64, sha: &str, cancel: &tokio_util::sync::CancellationToken,
        request: &str) -> Result<()> {
        let (service,access) = self.search_access(control,caller)?;
        let original = access.files.values().find(|file|file.id==id).cloned().ok_or_else(control::missing)?;
        if original.revision!=revision || original.sha256!=sha { return Err(control::conflict()); }
        let (hash,metadata)=checksum_prepositioned(&original.path,cancel,||control.read_scoped(caller,|_,_|Ok(())))?;
        if hash!=sha { return Err(control::conflict()); }
        let staging=service.data_dir.join(".staging");
        checked_directory(&staging)?;
        let backup=staging.join(format!("artifact-delete-{id}-r{revision}.backup"));
        let result=control.write_scoped(caller,|db,scope| {
            if cancel.is_cancelled() {return Err(control::stale());}
            let tree=Tree::load(db,scope)?;
            let current=file(&service.store.connection(),id)?;
            validate_file(&tree,&service.data_dir.join("web-library"),&current,2)?;
            if current.revision!=revision || current.sha256!=sha || current.path!=original.path
                || service.store.is_excluded(&current.path)? {return Err(control::conflict());}
            unchanged_prepositioned(&current.path,&metadata)?;
            service.store.connection().execute("INSERT INTO enterprise_artifact_deletions(file_id,revision,sha256,original,backup)
                VALUES(?,?,?,?,?)",params![id,revision,sha,store::path_text(&current.path)?,store::path_text(&backup)?])?;
            fs::hard_link(&current.path,&backup)?;
            unchanged_prepositioned(&current.path,&metadata)?;
            service.store.remove_path(&current.path)?;
            service.store.connection().execute("UPDATE managed_files SET state='deleted' WHERE id=? AND revision=?",params![id,revision])?;
            fs::remove_file(&current.path)?;
            control::bump_acl(db,&scope.tenant_id)?;
            control::audit(db,Some(&scope.tenant_id),Some(&scope.member_id),request,"artifact_file_removed",id)?;
            Ok(())
        });
        let recovered=recover_artifact_deletion(&service.data_dir,&service.store,id);
        if let Err(error)=result {
            recovered.context("产物更新失败，恢复旧文件时也发生错误")?;
            return Err(error);
        }
        recovered?;
        Ok(())
    }

    pub(crate) fn cli_file_action(
        &self,
        control: &Control,
        caller: &Scope,
        id: &str,
        revision: Option<i64>,
        action: &str,
        request: &str,
        cli_version: u64,
    ) -> Result<()> {
        if !matches!(action, "remove" | "restore") { return Err(control::invalid()); }
        self.file_action_checked(control, caller, id, revision, action, request, Some(cli_version))
    }

    /// Register a file already placed in an authorized tenant folder by the
    /// deployment operator. The file remains in place and is fingerprinted
    /// before it can become visible or be indexed.
    pub(crate) fn cli_add_existing_file(&self, control: &Control, caller: &Scope,
        requested: &Path, request: &str, cli_version: u64,
        disconnected: &tokio_util::sync::CancellationToken) -> Result<FileView> {
        let (service, visible) = self.search_access(control, caller)?;
        let base = service.data_dir.join("web-library");
        let name = component(requested.file_name().and_then(|name| name.to_str()).ok_or_else(control::invalid)?)?;
        let directory = requested.parent().ok_or_else(control::invalid)?;
        // Hashing a large original must not hold the shared control lock and
        // block other tenants. Check access first, then recheck it before commit.
        let new_file = control.read_scoped(caller, |db, scope| {
            if disconnected.is_cancelled() || service.cli.access_version() != cli_version || !service.cli.access().enabled {
                return Err(control::stale());
            }
            let tree = Tree::load(db, scope)?;
            let folder = tree.folders.values().find_map(|item| {
                tree.path(&base, &item.id).ok().filter(|path| path == directory).map(|_| item.id.clone())
            }).ok_or_else(control::denied)?;
            tree.permit(&folder, 2)?;
            checked_directory(directory)?;
            if service.store.is_excluded(directory)? { return Err(control::missing()); }
            let excluded = service.store.is_excluded(requested)?;
            let path = store::path_text(requested)?;
            let index = service.store.connection();
            let current: Option<(String,String)> = index.query_row(
                "SELECT id,state FROM managed_files WHERE path=? AND state<>'deleted'", [&path],
                |row| Ok((row.get(0)?,row.get(1)?))).optional()?;
            if let Some((id, state)) = &current {
                if excluded || state != "active" || !visible.files.get(&path).is_some_and(|file| file.id == *id) {
                    return Err(control::denied());
                }
            } else if excluded {
                let deleted: bool = index.query_row(
                    "SELECT EXISTS(SELECT 1 FROM managed_files WHERE path=? AND state='deleted')",
                    [&path], |row| row.get(0))?;
                if !deleted { return Err(control::denied()); }
            }
            Ok(current.is_none())
        })?;
        let (sha, original) = checksum_prepositioned(requested, disconnected, || {
                control.read_scoped(caller, |_, _| {
                    if service.cli.access_version() != cli_version || !service.cli.access().enabled {
                        return Err(control::stale());
                    }
                    Ok(())
                })
            })?;
        let operation = control::id();
        let root = control.write_scoped(caller, |db, scope| {
            if disconnected.is_cancelled() || service.cli.access_version() != cli_version || !service.cli.access().enabled { return Err(control::stale()); }
            let tree = Tree::load(db, scope)?;
            let folder = tree.folders.values().find_map(|item| {
                tree.path(&base, &item.id).ok().filter(|path| path == directory).map(|_| item.id.clone())
            }).ok_or_else(control::denied)?;
            tree.permit(&folder, 2)?;
            checked_directory(directory)?;
            if service.store.is_excluded(directory)? { return Err(control::missing()); }
            let path = store::path_text(requested)?;
            let connection = service.store.connection();
            let exists: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM managed_files WHERE path=? AND state<>'deleted')", [&path], |row| row.get(0))?;
            if exists == new_file { return Err(control::stale()); }
            drop(connection);
            unchanged_prepositioned(requested, &original)?;
            let root = service.store.roots()?.into_iter().find(|root| requested.starts_with(&root.path)).ok_or_else(control::denied)?.path;
            db.execute("INSERT INTO enterprise_cli_registration_intents(tenant_id,member_id,operation_id,kind,path,identity,root,rules_used,old_rules_sha256,new_rules_sha256) VALUES(?,?,?,'file',?,?,?,0,NULL,NULL)",
                params![scope.tenant_id,scope.member_id,operation,path,sha,root])?;
            Ok(root)
        })?;
        test_file_publish_crash("cli_registration_after_intent");
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            if disconnected.is_cancelled() || service.cli.access_version() != cli_version || !service.cli.access().enabled { return Err(control::stale()); }
            let tree = Tree::load(db, scope)?;
            let folder = tree.folders.values().find_map(|item| {
                tree.path(&base, &item.id).ok().filter(|path| path == directory).map(|_| item.id.clone())
            }).ok_or_else(control::denied)?;
            tree.permit(&folder, 2)?;
            checked_directory(directory)?;
            if service.store.is_excluded(directory)? { return Err(control::missing()); }
            let current_root = service.store.roots()?.into_iter().find(|item| requested.starts_with(&item.path)).ok_or_else(control::denied)?;
            if current_root.path != root { return Err(control::stale()); }
            let excluded = service.store.is_excluded(requested)?;
            let path = store::path_text(requested)?;
            let mut connection = service.store.connection();
            let tx = connection.transaction()?;
            let current: Option<(String,i64,String,String,String,String)> = tx.query_row(
                "SELECT id,revision,sha256,state,folder_id,name FROM managed_files WHERE path=? AND state<>'deleted'",
                [&path], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?))).optional()?;
            if current.is_none() != new_file { return Err(control::stale()); }
            if excluded {
                let deleted: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM managed_files WHERE path=? AND state='deleted')",
                    [&path], |row| row.get(0))?;
                if current.is_some() || !deleted { return Err(control::denied()); }
            }
            unchanged_prepositioned(requested, &original)?;
            if disconnected.is_cancelled() { return Err(control::stale()); }
            let (id, revision, created) = match current {
                Some((id, revision, previous, state, current_folder, current_name))
                    if state == "active" && previous == sha && current_folder == folder && current_name == name
                        && visible.files.get(&path).is_some_and(|file| file.id == id && file.revision == revision) => (id, revision, false),
                Some(_) => return Err(control::conflict()),
                None => {
                    let id = control::id();
                    tx.execute("INSERT INTO managed_files(id,folder_id,name,path,sha256,revision,state,uploaded_by)
                        VALUES(?,?,?,?,?,1,'active',?)", params![id,folder,name,path,sha,scope.session.user_id])?;
                    (id, 1, true)
                }
            };
            let old_exclusion: Option<String> = tx.query_row("SELECT root FROM root_exclusions WHERE path=?", [&path], |row| row.get(0)).optional()?;
            tx.execute("DELETE FROM root_exclusions WHERE path=?", [&path])?;
            let registered = if created { vec![(id.clone(),path.clone(),sha.clone())] } else { Vec::<(String,String,String)>::new() };
            tx.execute("INSERT INTO enterprise_cli_registration_commits(operation_id,kind,path,root,top_level,files,old_exclusion_root) VALUES(?,'file',?,?,0,?,?)",
                params![operation,path,root,serde_json::to_string(&registered)?,old_exclusion])?;
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request,
                if created { "cli_file_added" } else { "cli_file_reindexed" }, &id)?;
            tx.commit()?;
            test_file_publish_crash("cli_registration_after_tenant_commit");
            ensure!(db.execute("DELETE FROM enterprise_cli_registration_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "CLI 登记记录无效");
            Ok(FileView { id, folder_id:folder, name:name.to_owned(), revision, indexed:false })
        });
        let view = match result {
            Ok(view) => view,
            Err(error) => match recover_file_intents(control, Some(&caller.tenant_id)) {
                Ok(()) => { let _ = service.scan.send(IndexRequest::SyncWatches); return Err(error); }
                Err(recovery) => { eprintln!("CLI 文件登记待恢复：{recovery:#}");
                    return Err(control::Rejected(503,"cli_registration_recovery_required","文件登记未完成，请联系部署者检查并重启服务以完成恢复").into()); }
            },
        };
        test_file_publish_crash("cli_registration_after_control_commit");
        if let Err(error) = service.store.connection().execute("DELETE FROM enterprise_cli_registration_commits WHERE operation_id=?", [&operation]) {
            eprintln!("CLI 登记恢复标记清理失败：{error}");
        }
        Ok(view)
    }

    fn file_action_checked(
        &self,
        control: &Control,
        caller: &Scope,
        id: &str,
        revision: Option<i64>,
        action: &str,
        request: &str,
        cli_version: Option<u64>,
    ) -> Result<()> {
        let (service, access) = self.search_access(control, caller)?;
        let dependencies = note_dependencies(&service.store)?;
        let mut visible: HashMap<_,_> = access.files.values().map(|file|(file.id.clone(),file.clone())).collect();
        if !matches!(action, "remove" | "restore" | "delete" | "reindex") { return Err(control::invalid()); }
        let operation = control::id();
        let audit_action = if cli_version.is_some() && action == "remove" { "cli_remove" }
            else if cli_version.is_some() { "cli_restore" } else { action };
        let checked = |db: &Connection, scope: &Scope, visible: &mut HashMap<String,ManagedFile>| -> Result<ManagedFile> {
            if cli_version.is_some_and(|version| service.cli.access_version() != version || !service.cli.access().enabled) {
                return Err(control::stale());
            }
            let tree = Tree::load(db, scope)?;
            let file = file(&service.store.connection(), id)?;
            validate_file(&tree, &service.data_dir.join("web-library"), &file, 2)?;
            if service.store.is_excluded(file.path.parent().ok_or_else(control::missing)?)? {
                return Err(control::missing());
            }
            visible.insert(file.id.clone(),file.clone());
            if !note_visible(&file.id, &visible, &dependencies, &service.store, &mut HashSet::new(), &mut HashMap::new())? {
                return Err(control::missing());
            }
            if revision.is_some_and(|revision| revision != file.revision) {
                return Err(control::conflict());
            }
            Ok(file)
        };
        if action == "reindex" {
            if revision.is_none() || cli_version.is_some() {
                return Err(control::invalid());
            }
            return control.write_scoped(caller, |db, scope| {
                let file = checked(db, scope, &mut visible)?;
                if service.store.is_excluded(&file.path)? {
                    return Err(control::missing());
                }
                crate::service::reindex_file(store::path_text(&file.path)?, &service)
                    .map_err(anyhow::Error::msg)?;
                control::audit(db, Some(&scope.tenant_id), Some(&scope.member_id), request, "file_reindex", id)?;
                Ok(())
            });
        }
        let file = control.write_scoped(caller, |db, scope| {
            let file = checked(db, scope, &mut visible)?;
            db.execute("INSERT INTO enterprise_action_intents(tenant_id,member_id,operation_id,file_id,revision,path,sha256,action,audit_action,request_id)
                VALUES(?,?,?,?,?,?,?,?,?,?)",params![scope.tenant_id,scope.member_id,operation,id,file.revision,
                    store::path_text(&file.path)?,file.sha256,action,audit_action,request])?;
            Ok(file)
        })?;
        test_file_publish_crash("action_after_intent");
        let mut published = false;
        let result = control.write_scoped_file_operation(caller, &operation, |db, scope| {
            let current = checked(db, scope, &mut visible)?;
            if current.path != file.path || current.revision != file.revision || current.sha256 != file.sha256 {
                return Err(control::conflict());
            }
            match action {
                "remove" | "delete" => {
                    if action == "delete" && checksum(&file.path)? != file.sha256 { return Err(control::conflict()); }
                    service.store.remove_enterprise_file(&file.path, &operation, id, action == "delete")?;
                }
                "restore" => {
                    if checksum(&file.path)? != file.sha256 {
                        return Err(control::conflict());
                    }
                    service.store.restore_enterprise_file(&file.path, &operation, id)?;
                }
                _ => return Err(control::invalid()),
            }
            published = true;
            test_file_publish_crash("action_after_tenant_commit");
            if action == "delete" {
                if checksum(&file.path)? != file.sha256 { return Err(control::conflict()); }
                fs::remove_file(&file.path)?;
                test_file_publish_crash("action_after_delete_file");
            }
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(
                db,
                Some(&scope.tenant_id),
                Some(&scope.member_id),
                request,
                audit_action,
                id,
            )?;
            ensure!(db.execute("DELETE FROM enterprise_action_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![scope.tenant_id,scope.member_id,operation])? == 1, "文件操作记录无效");
            Ok(())
        });
        if let Err(error) = result {
            match recover_file_intents(control, Some(&caller.tenant_id)) {
                Ok(()) if published && action == "restore" => { queue_file(&service, &file.path)?; }
                Ok(()) => {}
                Err(recovery) => eprintln!("文件操作待恢复：{recovery:#}"),
            }
            return Err(error);
        }
        test_file_publish_crash("action_after_control_commit");
        if let Err(error) = service.store.connection().execute("DELETE FROM enterprise_file_action_commits WHERE operation_id=?", [&operation]) {
            eprintln!("文件恢复标记清理失败：{error}");
        }
        if action == "restore" { queue_file(&service, &file.path)?; }
        Ok(())
    }
}

// Complete the same per-tenant cleanup before releasing the recovery gate.
// Startup recovery passes no live service because tenant services are not yet open.
fn clear_tenant_files(data: &Path, service: Option<&Service>) -> Result<()> {
    let parent = data.join("member-data");
    if parent.try_exists()? {
        checked_directory(&parent)?;
        for entry in fs::read_dir(&parent)? {
            let path = entry?.path();
            let name = path.file_name().and_then(|s| s.to_str()).ok_or_else(control::conflict)?;
            Uuid::parse_str(name).map_err(|_| control::conflict())?;
            checked_directory(&path)?;
            sag_protocol::photo::clear_attachments(&path)?;
        }
    }
    sag_protocol::photo::clear_attachments(data)?;
    crate::models::clear_secrets(data)?;
    if let Some(service) = service {
        service.cli.configure(sag_protocol::Access::default())?;
    } else {
        crate::cli_service::CliService::reset_persisted_access(data)?;
    }
    for name in [".online-staging", ".artifact-staging", "document-folds"] {
        match fs::remove_dir_all(data.join(name)) {
            Ok(()) => {},
            Err(error) if error.kind() == io::ErrorKind::NotFound => {},
            Err(error) => return Err(error.into()),
        }
    }
    if let Some(service) = service {
        locked(&service.agent_artifacts.scan)?.clear();
        locked(&service.agent_artifacts.enterprise_scan)?.clear();
    }
    Ok(())
}

fn finish_tenant_clear(db: &Connection, tenant: &str, member: &str, request: &str) -> Result<()> {
    db.execute("DELETE FROM member_preferences WHERE tenant_id=?", [tenant])?;
    db.execute("DELETE FROM enterprise_online_jobs WHERE tenant_id=?", [tenant])?;
    db.execute("UPDATE enterprise_api_keys SET revoked_at=?,scope_version=scope_version+1 WHERE tenant_id=? AND revoked_at IS NULL",
        params![control::now(),tenant])?;
    control::bump_acl(db, tenant)?;
    control::audit(db, Some(tenant), Some(member), request, "tenant_data_cleared", tenant)
}

fn queue_file(service: &Service, path: &Path) -> Result<()> {
    let root = service
        .store
        .roots()?
        .into_iter()
        .find(|root| path.starts_with(&root.path))
        .context("资料目录尚未接入索引")?;
    service.scan.send(IndexRequest::Paths {
        root: root.path,
        paths: vec![path.to_owned()],
    })?;
    Ok(())
}

/// Recover a publication whose tenant commit may have preceded the control
/// commit. This runs under the control lock before requests are admitted.
pub(crate) fn recover_all_file_intents(control: &Control) -> Result<()> {
    let tenants = control.read(|db| {
        let mut query = db.prepare("SELECT tenant_id FROM enterprise_file_intents UNION
            SELECT tenant_id FROM enterprise_conversion_intents UNION
            SELECT tenant_id FROM enterprise_folder_intents UNION
            SELECT tenant_id FROM enterprise_action_intents UNION
            SELECT tenant_id FROM enterprise_maintenance_intents UNION
            SELECT tenant_id FROM enterprise_folder_delete_intents UNION
            SELECT tenant_id FROM enterprise_folder_action_intents UNION
            SELECT tenant_id FROM enterprise_folder_rename_intents UNION
            SELECT tenant_id FROM enterprise_cli_registration_intents ORDER BY tenant_id")?;
        let rows = query.query_map([], |row| row.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })?;
    for tenant in tenants {
        if let Err(error) = recover_file_intents(control, Some(&tenant)) {
            eprintln!("租户 {tenant} 的文件操作待恢复：{error:#}");
        }
    }
    Ok(())
}

pub(crate) fn recover_file_intents(control: &Control, tenant_filter: Option<&str>) -> Result<()> {
    folder_rename::recover(control, tenant_filter)?;
    recover_intents(control, tenant_filter, None)
}

fn recover_intents(control: &Control, tenant_filter: Option<&str>, upload: Option<(&str, &str)>) -> Result<()> {
    let cleanup = control.write(|db| {
        let mut folder_cleanup = Vec::new();
        let (member_filter, operation_filter) = upload.unzip();
        let intents = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,file_id,revision,sha256,request_id
                FROM enterprise_file_intents WHERE (?1 IS NULL OR tenant_id=?1)
                AND (?2 IS NULL OR (member_id=?2 AND operation_id=?3)) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,member_filter,operation_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,id,target_revision,target_sha,request) in intents {
            for value in [&tenant,&member,&operation,&id] { Uuid::parse_str(value)?; }
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let mut tenant_db = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            tenant_db.busy_timeout(std::time::Duration::from_secs(5))?;
            tenant_db.execute_batch("PRAGMA foreign_keys=ON;")?;
            let record: Option<(String,i64,String,PathBuf)> = tenant_db.query_row(
                "SELECT state,revision,sha256,path FROM managed_files WHERE id=?", [&id],
                |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,PathBuf::from(r.get::<_,String>(3)?))),
            ).optional()?;
            if let Some((state,revision,sha,path)) = record {
                let library = data.join("web-library");
                ensure!(path.starts_with(&library) && path != library, "待恢复的文件不在租户资料目录内");
                checked_directory(path.parent().context("待恢复的目录无效")?)?;
                let staging = data.join(".staging");
                checked_directory(&staging)?;
                let backup = staging.join(format!("{member}-{operation}.backup"));
                let unpublished = staging.join(format!("{member}-{operation}.unpublished"));
                let check_file = |file: &Path| -> Result<()> {
                    ensure!(file.symlink_metadata()?.is_file() && file.canonicalize()? == file,
                        "待恢复文件路径无效");
                    Ok(())
                };
                let archive_target = || -> Result<()> {
                    check_file(&path)?;
                    ensure!(checksum(&path)? == target_sha, "待恢复的文件内容与登记不符");
                    if unpublished.symlink_metadata().is_ok() {
                        check_file(&unpublished)?;
                        ensure!(checksum(&unpublished)? == target_sha, "待恢复的暂存内容不符");
                        fs::remove_file(&path)?;
                    } else {
                        fs::rename(&path, &unpublished)?;
                    }
                    Ok(())
                };
                if state == "active" && revision == target_revision && sha == target_sha {
                    check_file(&path)?;
                    ensure!(checksum(&path)? == target_sha, "已提交文件与登记内容不符");
                    if target_revision != 1 {
                        control::bump_acl(db, &tenant)?;
                    }
                    control::audit(db, Some(&tenant), Some(&member), &request, "file_published", &id)?;
                } else if state == "pending" && revision == 1 && target_revision == 1 && sha == target_sha {
                    if path.symlink_metadata().is_ok() { archive_target()?; }
                    let tx = tenant_db.transaction()?;
                    tx.execute("DELETE FROM managed_operations WHERE member_id=? AND operation_id=? AND file_id=?",
                        params![member,operation,id])?;
                    ensure!(tx.execute("DELETE FROM managed_files WHERE id=? AND state='pending' AND revision=1 AND sha256=?",
                        params![id,target_sha])? == 1, "待恢复的文件登记已改变");
                    tx.commit()?;
                } else if state == "active" && target_revision == revision + 1 {
                    let old_present = path.symlink_metadata().is_ok();
                    if old_present { check_file(&path)?; }
                    if !old_present || checksum(&path)? != sha {
                        check_file(&backup)?;
                        ensure!(checksum(&backup)? == sha, "换版备份与原文件不符");
                        if old_present { archive_target()?; }
                        fs::rename(&backup, &path)?;
                    }
                    tenant_db.execute("DELETE FROM managed_operations WHERE member_id=? AND operation_id=? AND file_id=? AND revision=?",
                        params![member,operation,id,target_revision])?;
                } else {
                    anyhow::bail!("待恢复的文件登记状态无效");
                }
            }
            db.execute("DELETE FROM enterprise_file_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
        }
        if upload.is_some() { return Ok(folder_cleanup); }
        let conversions = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,file_id,revision,source_sha256,output,output_sha256,new_sha256,request_id
                FROM enterprise_conversion_intents WHERE (? IS NULL OR tenant_id=?) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,tenant_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
                r.get::<_,i64>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,r.get::<_,String>(8)?,r.get::<_,String>(9)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,id,revision,source_sha,output,old_sha,new_sha,request) in conversions {
            for value in [&tenant,&member,&operation,&id] { Uuid::parse_str(value)?; }
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let tenant_db = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            tenant_db.busy_timeout(std::time::Duration::from_secs(5))?;
            let (state,current_revision,current_source,current_output): (String,i64,String,String) = tenant_db.query_row(
                "SELECT f.state,f.revision,f.sha256,c.output_hash FROM managed_files f
                 JOIN conversions c ON c.source=f.path AND c.output=? AND c.valid=1 WHERE f.id=?",
                params![output,id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
            )?;
            ensure!(state == "active" && current_source == source_sha, "待恢复的转换来源已改变");
            let output = PathBuf::from(output);
            ensure!(output.starts_with(&data) && output != data, "转换稿不在租户数据目录内");
            checked_directory(output.parent().context("转换稿目录无效")?)?;
            let staging = data.join(".staging");
            checked_directory(&staging)?;
            let backup = staging.join(format!("{member}-{operation}.converted-backup"));
            let unpublished = staging.join(format!("{member}-{operation}.converted-unpublished"));
            let check_file = |file: &Path| -> Result<()> {
                ensure!(file.symlink_metadata()?.is_file() && file.canonicalize()? == file, "待恢复的转换稿路径无效");
                Ok(())
            };
            if current_revision == revision && current_output == old_sha {
                let exists = output.symlink_metadata().is_ok();
                if exists { check_file(&output)?; }
                if !exists || checksum(&output)? != old_sha {
                    check_file(&backup)?;
                    ensure!(checksum(&backup)? == old_sha, "转换稿备份与原版本不符");
                    if exists {
                        ensure!(checksum(&output)? == new_sha, "转换稿已被外部修改，请检查后恢复");
                        if unpublished.symlink_metadata().is_ok() {
                            check_file(&unpublished)?;
                            ensure!(checksum(&unpublished)? == checksum(&output)?, "待恢复的转换稿暂存内容不符");
                            fs::remove_file(&output)?;
                        } else {
                            fs::rename(&output, &unpublished)?;
                        }
                    }
                    else {
                        check_file(&unpublished)?;
                        ensure!(checksum(&unpublished)? == new_sha, "待恢复的转换稿暂存内容不符");
                    }
                    fs::rename(&backup, &output)?;
                }
            } else if current_revision == revision + 1 && current_output == new_sha && current_output != old_sha {
                check_file(&output)?;
                ensure!(checksum(&output)? == current_output, "已提交的转换稿与登记内容不符");
                control::bump_acl(db, &tenant)?;
                control::audit(db, Some(&tenant), Some(&member), &request, "converted_document_saved", &id)?;
            } else {
                anyhow::bail!("待恢复的转换稿版本无效");
            }
            if backup.symlink_metadata().is_ok() {
                check_file(&backup)?;
                ensure!(checksum(&backup)? == old_sha, "转换稿备份与原版本不符");
                fs::remove_file(&backup)?;
            }
            db.execute("DELETE FROM enterprise_conversion_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
        }
        let folders = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,folder_id,directory,old_sha256,new_sha256,request_id
                FROM enterprise_folder_intents WHERE (? IS NULL OR tenant_id=?) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,tenant_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
                r.get::<_,String>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,folder,directory,old_sha,new_sha,request) in folders {
            for value in [&tenant,&member,&operation,&folder] { Uuid::parse_str(value)?; }
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let tenant_db = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            tenant_db.busy_timeout(std::time::Duration::from_secs(5))?;
            let marker: Option<String> = tenant_db.query_row(
                "SELECT rules_sha256 FROM enterprise_folder_index_commits WHERE operation_id=?", [&operation], |r| r.get(0)
            ).optional()?;
            let directory = PathBuf::from(directory);
            ensure!(directory.starts_with(data.join("web-library")) && directory != data.join("web-library"), "待恢复的目录不在租户资料目录内");
            checked_directory(&directory)?;
            let staging = data.join(".staging");
            checked_directory(&staging)?;
            let rules = directory.join(".sagignore");
            let backup = staging.join(format!("{member}-{operation}.folder-backup"));
            let unpublished = staging.join(format!("{member}-{operation}.folder-unpublished"));
            let check_file = |file: &Path| -> Result<()> {
                ensure!(file.symlink_metadata()?.is_file() && file.canonicalize()? == file, "待恢复的规则文件路径无效");
                Ok(())
            };
            let current_sha = match rules.symlink_metadata() {
                Ok(_) => { check_file(&rules)?; Some(checksum(&rules)?) }
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            if let Some(marker) = marker {
                ensure!(marker == new_sha && current_sha.as_deref() == Some(new_sha.as_str()), "已提交的目录规则已被外部修改");
                control::bump_acl(db, &tenant)?;
                control::audit(db, Some(&tenant), Some(&member), &request, "folder_index_options_updated", &folder)?;
                folder_cleanup.push((tenant.clone(),operation.clone(),"folder"));
            } else if current_sha != old_sha {
                if current_sha.as_deref() == Some(new_sha.as_str()) {
                    if unpublished.symlink_metadata().is_ok() {
                        check_file(&unpublished)?;
                        ensure!(checksum(&unpublished)? == new_sha, "待恢复的目录规则暂存内容不符");
                        fs::remove_file(&rules)?;
                    } else {
                        fs::rename(&rules, &unpublished)?;
                    }
                } else {
                    ensure!(current_sha.is_none() && old_sha.is_some() && unpublished.symlink_metadata().is_ok(),
                        "目录规则已被外部修改，请检查后恢复");
                    check_file(&unpublished)?;
                    ensure!(checksum(&unpublished)? == new_sha, "待恢复的目录规则暂存内容不符");
                }
                if let Some(old_sha) = &old_sha {
                    check_file(&backup)?;
                    ensure!(checksum(&backup)? == *old_sha, "目录规则备份与原版本不符");
                    fs::rename(&backup, &rules)?;
                }
            }
            if backup.symlink_metadata().is_ok() {
                check_file(&backup)?;
                ensure!(old_sha.as_ref().is_some_and(|sha| checksum(&backup).is_ok_and(|actual| actual == *sha)),
                    "目录规则备份与原版本不符");
                fs::remove_file(&backup)?;
            }
            db.execute("DELETE FROM enterprise_folder_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
        }
        let actions = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,file_id,revision,path,sha256,action,audit_action,request_id
                FROM enterprise_action_intents WHERE (? IS NULL OR tenant_id=?) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,tenant_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
                r.get::<_,i64>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,
                r.get::<_,String>(8)?,r.get::<_,String>(9)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,id,revision,path,sha,action,audit_action,request) in actions {
            for value in [&tenant,&member,&operation,&id] { Uuid::parse_str(value)?; }
            ensure!(matches!(action.as_str(),"remove"|"restore"|"delete") &&
                matches!(audit_action.as_str(),"remove"|"restore"|"delete"|"cli_remove"|"cli_restore"), "待恢复的文件操作无效");
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let tenant_db = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            tenant_db.busy_timeout(std::time::Duration::from_secs(5))?;
            let marker: Option<(String,String)> = tenant_db.query_row(
                "SELECT action,file_id FROM enterprise_file_action_commits WHERE operation_id=?", [&operation],
                |r| Ok((r.get(0)?,r.get(1)?)),
            ).optional()?;
            if let Some(marker) = marker {
                ensure!(marker == (action.clone(),id.clone()), "文件操作恢复标记不符");
                let (state,current_revision,current_sha,current_path): (String,i64,String,String) = tenant_db.query_row(
                    "SELECT state,revision,sha256,path FROM managed_files WHERE id=?", [&id],
                    |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
                )?;
                ensure!(current_revision==revision && current_sha==sha && current_path==path &&
                    state==if action=="delete" {"deleted"} else {"active"}, "待恢复的文件登记已改变");
                let excluded: bool = tenant_db.query_row("SELECT EXISTS(SELECT 1 FROM root_exclusions WHERE path=?)", [&path], |r| r.get(0))?;
                ensure!(excluded == (action != "restore"), "待恢复的文件排除状态不符");
                let path = PathBuf::from(path);
                ensure!(path.starts_with(data.join("web-library")) && path != data.join("web-library"), "待恢复文件路径无效");
                checked_directory(path.parent().context("待恢复文件目录无效")?)?;
                match path.symlink_metadata() {
                    Ok(metadata) => {
                        ensure!(metadata.is_file() && path.canonicalize()? == path && checksum(&path)? == sha,
                            "待恢复文件已被外部修改");
                        if action == "delete" { fs::remove_file(&path)?; }
                    }
                    Err(error) if error.kind()==io::ErrorKind::NotFound && action=="delete" => {}
                    Err(error) => return Err(error.into()),
                }
                control::bump_acl(db, &tenant)?;
                control::audit(db, Some(&tenant), Some(&member), &request, &audit_action, &id)?;
                folder_cleanup.push((tenant.clone(),operation.clone(),"action"));
            }
            db.execute("DELETE FROM enterprise_action_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
        }
        let registrations = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,kind,path,identity,root,rules_used,old_rules_sha256,new_rules_sha256
                FROM enterprise_cli_registration_intents WHERE (? IS NULL OR tenant_id=?) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,tenant_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
                r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,i64>(7)?,
                r.get::<_,Option<String>>(8)?,r.get::<_,Option<String>>(9)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,kind,path,identity,root,rules_used,old_rules,new_rules) in registrations {
            for value in [&tenant,&member,&operation] { Uuid::parse_str(value)?; }
            ensure!(matches!(kind.as_str(), "folder" | "file"), "待恢复的 CLI 登记类型无效");
            ensure!((rules_used == 0 && old_rules.is_none() && new_rules.is_none()) ||
                (kind == "folder" && rules_used == 1 && new_rules.is_some()), "待恢复的 CLI 规则记录无效");
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let path = PathBuf::from(path);
            ensure!(path.starts_with(data.join("web-library")) && path != data.join("web-library")
                && path.starts_with(&root), "待恢复的 CLI 登记路径无效");
            if kind == "folder" {
                ensure!(deletion_directory_identity(&path)? == identity, "待恢复的 CLI 目录已被外部修改");
            } else {
                checked_directory(path.parent().context("待恢复文件目录无效")?)?;
                ensure!(identity.len() == 64 && identity.bytes().all(|b| b.is_ascii_hexdigit()), "待恢复文件摘要无效");
            }
            if rules_used == 1 {
                let staging = data.join(".staging");checked_directory(&staging)?;
                let backup = staging.join(format!("{member}-{operation}.cli-registration-backup"));
                let rules = path.join(".sagignore");
                let check_file = |file: &Path| -> Result<()> {
                    ensure!(file.symlink_metadata()?.is_file() && file.canonicalize()? == file, "待恢复规则文件路径无效");
                    Ok(())
                };
                let current = match rules.symlink_metadata() {
                    Ok(_) => { check_file(&rules)?; Some(checksum(&rules)?) }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                if current != old_rules {
                    ensure!(current == new_rules, "CLI 目录规则已被外部修改");
                    if let Some(old) = &old_rules {
                        check_file(&backup)?;ensure!(checksum(&backup)? == *old, "CLI 目录规则备份不符");
                        fs::rename(&backup, &rules)?;
                    } else { fs::remove_file(&rules)?; }
                }
                if !path_is_missing(&backup)? {
                    check_file(&backup)?;
                    ensure!(old_rules.as_ref().is_some_and(|old| checksum(&backup).is_ok_and(|sha| sha == *old)), "CLI 目录规则备份不符");
                    fs::remove_file(&backup)?;
                }
            }
            let store = Store::open_enterprise(&data, &tenant)?;
            let marker: Option<(String,String,String,i64,String,Option<String>)> = store.connection().query_row(
                "SELECT kind,path,root,top_level,files,old_exclusion_root FROM enterprise_cli_registration_commits WHERE operation_id=?",
                [&operation], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
            ).optional()?;
            if let Some((saved_kind,saved_path,saved_root,top_level,files,old_exclusion)) = marker {
                ensure!(saved_kind == kind && saved_path == store::path_text(&path)? && saved_root == root
                    && matches!(top_level,0|1), "CLI 登记恢复标记不符");
                let files: Vec<(String,String,String)> = serde_json::from_str(&files)?;
                if kind == "folder" {
                    ensure!(old_exclusion.is_none(), "CLI 目录登记恢复标记不符");
                    for (id,file_path,_) in &files {
                        Uuid::parse_str(id)?;
                        ensure!(Path::new(file_path).starts_with(&path) && Path::new(file_path) != path, "待回滚文件路径无效");
                    }
                } else {
                    ensure!(top_level == 0 && files.len() <= 1 && old_exclusion.as_ref().is_none_or(|old| old == &root), "CLI 文件登记恢复标记不符");
                    for (id,file_path,sha) in &files {
                        Uuid::parse_str(id)?;
                        ensure!(Path::new(file_path) == path && sha == &identity, "待回滚文件登记不符");
                    }
                }
                store.rollback_enterprise_registration(&operation,&kind,&path,&root,top_level == 1,&files,old_exclusion.as_deref())?;
            }
            db.execute("DELETE FROM enterprise_cli_registration_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
        }
        let folder_actions = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,folder_id,path,identity,action,audit_action,request_id,rules_used,old_rules_sha256,new_rules_sha256
                FROM enterprise_folder_action_intents WHERE (? IS NULL OR tenant_id=?) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,tenant_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
                r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,
                r.get::<_,String>(8)?,r.get::<_,i64>(9)?,r.get::<_,Option<String>>(10)?,r.get::<_,Option<String>>(11)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,folder,path,identity,action,audit_action,request,rules_used,old_rules,new_rules) in folder_actions {
            for value in [&tenant,&member,&operation,&folder] { Uuid::parse_str(value)?; }
            ensure!(matches!(action.as_str(),"remove"|"restore"|"reindex") && matches!(audit_action.as_str(),
                "folder_removed"|"folder_restored"|"cli_folder_removed"|"cli_folder_restored"|"cli_folder_reindexed"), "待恢复的目录操作无效");
            ensure!((rules_used == 0 && old_rules.is_none() && new_rules.is_none()) ||
                (rules_used == 1 && new_rules.is_some()), "待恢复的目录规则记录无效");
            let active: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE tenant_id=? AND id=? AND state='active')",
                params![tenant,folder], |row| row.get(0))?;
            ensure!(active, "待恢复目录状态不符");
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let path = PathBuf::from(path);
            ensure!(path.starts_with(data.join("web-library")) && path != data.join("web-library")
                && deletion_directory_identity(&path)? == identity, "待恢复目录已被外部修改");
            let tenant_db = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            tenant_db.busy_timeout(std::time::Duration::from_secs(5))?;
            let excluded: bool = tenant_db.query_row("SELECT EXISTS(SELECT 1 FROM root_exclusions WHERE path=?)",
                [store::path_text(&path)?], |row| row.get(0))?;
            let reindex_marker: Option<String> = tenant_db.query_row("SELECT action FROM enterprise_maintenance_commits WHERE operation_id=?",
                [&operation], |row| row.get(0)).optional()?;
            if let Some(marker) = &reindex_marker { ensure!(action == "reindex" && marker == "folder_reindex", "目录恢复标记不符"); }
            let completed = match action.as_str() {
                "remove" => excluded,
                "restore" => !excluded,
                "reindex" => reindex_marker.is_some(),
                _ => unreachable!(),
            };
            if rules_used == 1 {
                let staging = data.join(".staging");
                checked_directory(&staging)?;
                let backup = staging.join(format!("{member}-{operation}.folder-action-backup"));
                let rules = path.join(".sagignore");
                let check_file = |file: &Path| -> Result<()> {
                    ensure!(file.symlink_metadata()?.is_file() && file.canonicalize()? == file, "待恢复规则文件路径无效");
                    Ok(())
                };
                let current = match rules.symlink_metadata() {
                    Ok(_) => { check_file(&rules)?; Some(checksum(&rules)?) }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                if completed {
                    ensure!(current == new_rules, "已提交的目录规则已被外部修改");
                } else if current != old_rules {
                    ensure!(current == new_rules, "目录规则已被外部修改");
                    if let Some(old) = &old_rules {
                        check_file(&backup)?;
                        ensure!(checksum(&backup)? == *old, "目录规则备份不符");
                        fs::rename(&backup, &rules)?;
                    } else { fs::remove_file(&rules)?; }
                }
                if !path_is_missing(&backup)? {
                    check_file(&backup)?;
                    ensure!(old_rules.as_ref().is_some_and(|old| checksum(&backup).is_ok_and(|sha| sha == *old)), "目录规则备份不符");
                    fs::remove_file(&backup)?;
                }
            }
            if completed {
                control::bump_acl(db, &tenant)?;
                control::audit(db, Some(&tenant), Some(&member), &request, &audit_action, &folder)?;
                if action == "reindex" { folder_cleanup.push((tenant.clone(),operation.clone(),"maintenance")); }
            }
            db.execute("DELETE FROM enterprise_folder_action_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
        }
        let folder_deletions = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,folder_id,path,identity
                FROM enterprise_folder_delete_intents WHERE (? IS NULL OR tenant_id=?) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,tenant_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,folder,path,identity) in folder_deletions {
            for value in [&tenant,&member,&operation,&folder] { Uuid::parse_str(value)?; }
            let deleted: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE tenant_id=? AND id=? AND state='deleted')",
                params![tenant,folder], |row| row.get(0))?;
            ensure!(deleted, "待删除目录状态不符");
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let store = Store::open_enterprise(&data, &tenant)?;
            finish_folder_deletion(&data, &store, Path::new(&path), &operation, &identity)?;
            db.execute("DELETE FROM enterprise_folder_delete_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
            folder_cleanup.push((tenant.clone(),operation.clone(),"maintenance"));
        }
        let maintenance = {
            let mut query = db.prepare("SELECT tenant_id,member_id,operation_id,action,request_id
                FROM enterprise_maintenance_intents WHERE (? IS NULL OR tenant_id=?) ORDER BY tenant_id,operation_id")?;
            let rows = query.query_map(params![tenant_filter,tenant_filter], |r| Ok((
                r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,String>(3)?,r.get::<_,String>(4)?,
            )))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (tenant,member,operation,action,request) in maintenance {
            for value in [&tenant,&member,&operation] { Uuid::parse_str(value)?; }
            ensure!(matches!(action.as_str(),"clear"|"remove_roots"), "待恢复的租户维护操作无效");
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let tenant_db = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            tenant_db.busy_timeout(std::time::Duration::from_secs(5))?;
            let committed: Option<String> = tenant_db.query_row(
                "SELECT action FROM enterprise_maintenance_commits WHERE operation_id=?", [&operation], |row| row.get(0),
            ).optional()?;
            if let Some(committed) = committed {
                ensure!(committed == action, "租户维护恢复标记不符");
                if action == "clear" {
                    clear_tenant_files(&data, None)?;
                    finish_tenant_clear(db, &tenant, &member, &request)?;
                } else {
                    control::bump_acl(db, &tenant)?;
                    control::audit(db, Some(&tenant), Some(&member), &request, "tenant_roots_removed", &tenant)?;
                }
                folder_cleanup.push((tenant.clone(),operation.clone(),"maintenance"));
            }
            db.execute("DELETE FROM enterprise_maintenance_intents WHERE tenant_id=? AND member_id=? AND operation_id=?",
                params![tenant,member,operation])?;
        }
        Ok(folder_cleanup)
    })?;
    for (tenant, operation, kind) in cleanup {
        let result = (|| -> Result<()> {
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let db = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            db.busy_timeout(std::time::Duration::from_secs(5))?;
            let sql = match kind {
                "folder" => "DELETE FROM enterprise_folder_index_commits WHERE operation_id=?",
                "action" => "DELETE FROM enterprise_file_action_commits WHERE operation_id=?",
                "maintenance" => "DELETE FROM enterprise_maintenance_commits WHERE operation_id=?",
                _ => unreachable!(),
            };
            db.execute(sql, [&operation])?;
            Ok(())
        })();
        if let Err(error) = result { eprintln!("目录索引恢复标记清理失败：{error:#}"); }
    }
    Ok(())
}

pub(crate) fn recover_replacements(data: &Path, store: &Store) -> Result<()> {
    let staging = data.join(".staging");
    if !staging.try_exists()? {
        return Ok(());
    }
    checked_directory(&staging)?;
    let library = data.join("web-library");
    let db = store.connection();
    let mut query = db.prepare(
        "SELECT o.member_id,o.operation_id,o.revision,f.path,f.revision,f.sha256,f.state
        FROM managed_operations o JOIN managed_files f ON f.id=o.file_id WHERE o.revision>1",
    )?;
    let rows = query.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            PathBuf::from(row.get::<_, String>(3)?),
            row.get::<_, i64>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;
    for row in rows {
        let (member, operation, target_revision, target, revision, sha, state) = row?;
        Uuid::parse_str(&member)?;
        Uuid::parse_str(&operation)?;
        let backup = staging.join(format!("{member}-{operation}.backup"));
        if !backup.try_exists()? {
            continue;
        }
        ensure!(
            backup.symlink_metadata()?.is_file() && backup.canonicalize()? == backup,
            "换版备份路径无效"
        );
        if state == "active" && target_revision == revision + 1 {
            ensure!(target.starts_with(&library), "换版资料路径无效");
            checked_directory(target.parent().context("资料目录无效")?)?;
            if target.try_exists()? {
                ensure!(
                    target.symlink_metadata()?.is_file() && target.canonicalize()? == target,
                    "换版资料路径无效"
                );
            }
            if !checksum(&target).is_ok_and(|hash| hash == sha) {
                ensure!(checksum(&backup)? == sha, "换版备份与登记修订不符");
                fs::rename(&backup, &target)?;
                continue;
            }
        }
        fs::remove_file(backup)?;
    }
    Ok(())
}

fn recover_artifact_deletion(data: &Path, store: &Store, id: &str) -> Result<()> {
    let record: Option<(i64,String,PathBuf,PathBuf,String,i64,String)> = {
        let db=store.connection();
        db.query_row("SELECT d.revision,d.sha256,d.original,d.backup,f.state,f.revision,f.sha256
            FROM enterprise_artifact_deletions d JOIN managed_files f ON f.id=d.file_id WHERE d.file_id=?",
            [id],|r|Ok((r.get(0)?,r.get(1)?,PathBuf::from(r.get::<_,String>(2)?),PathBuf::from(r.get::<_,String>(3)?),
                r.get(4)?,r.get(5)?,r.get(6)?))).optional()?
    };
    let Some((revision,sha,original,backup,state,current_revision,current_sha))=record else {return Ok(());};
    ensure!(original.starts_with(data.join("web-library")) && backup.parent()==Some(data.join(".staging").as_path()),
        "产物恢复路径无效");
    let has_backup=match backup.symlink_metadata() {
        Ok(meta) => {ensure!(meta.is_file() && backup.canonicalize()?==backup,"产物恢复备份不可用");true}
        Err(error) if error.kind()==io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    if has_backup {ensure!(checksum(&backup)?==sha,"产物恢复备份与原文件不符");}
    match state.as_str() {
        "active" => {
            ensure!(current_revision==revision && current_sha==sha,"产物已更新，保留恢复备份供检查");
            match original.symlink_metadata() {
                Ok(meta) => ensure!(meta.is_file() && checksum(&original)?==sha,"产物已更新，保留恢复备份供检查"),
                Err(error) if error.kind()==io::ErrorKind::NotFound && has_backup => {
                    checked_directory(original.parent().context("产物目录无效")?)?;
                    fs::hard_link(&backup,&original)?;
                }
                Err(error) => return Err(error.into()),
            }
            if has_backup && store.is_excluded(&original)? {store.restore_removed_file(&original)?;}
        }
        "deleted" => {
            match original.symlink_metadata() {
                Ok(meta) => {
                    ensure!(meta.is_file() && current_revision==revision && current_sha==sha && checksum(&original)?==sha,
                        "产物已更新，保留恢复备份供检查");
                    fs::remove_file(&original)?;
                }
                Err(error) if error.kind()==io::ErrorKind::NotFound => {},
                Err(error) => return Err(error.into()),
            }
        }
        _ => anyhow::bail!("产物恢复状态无效"),
    }
    if has_backup {fs::remove_file(&backup)?;}
    store.connection().execute("DELETE FROM enterprise_artifact_deletions WHERE file_id=?",[id])?;
    Ok(())
}

pub(crate) fn recover_artifact_deletions(data: &Path, store: &Store) -> Result<()> {
    let ids = {
        let db=store.connection();
        let mut query=db.prepare("SELECT file_id FROM enterprise_artifact_deletions")?;
        let rows=query.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    for id in ids {recover_artifact_deletion(data,store,&id)?;}
    Ok(())
}

pub(crate) fn database(store: &Store) -> Result<()> {
    store.connection().execute_batch("CREATE TABLE IF NOT EXISTS managed_files(
        id TEXT PRIMARY KEY,
        folder_id TEXT NOT NULL,
        name TEXT NOT NULL,
        path TEXT NOT NULL,
        sha256 TEXT NOT NULL,
        revision INTEGER NOT NULL CHECK(revision>0),
        state TEXT NOT NULL CHECK(state IN ('pending','active','deleted')),
        uploaded_by TEXT NOT NULL);
        CREATE UNIQUE INDEX IF NOT EXISTS current_managed_path ON managed_files(path) WHERE state<>'deleted';
        CREATE TABLE IF NOT EXISTS enterprise_documents(
        document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
        file_id TEXT NOT NULL REFERENCES managed_files(id),
        revision INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS enterprise_document_revision ON enterprise_documents(file_id,revision);
        CREATE TABLE IF NOT EXISTS managed_operations(
        member_id TEXT NOT NULL,
        operation_id TEXT NOT NULL,
        file_id TEXT NOT NULL REFERENCES managed_files(id),
        signature TEXT NOT NULL,
        revision INTEGER NOT NULL,
        PRIMARY KEY(member_id,operation_id));
        CREATE TABLE IF NOT EXISTS enterprise_folder_index_commits(
        operation_id TEXT PRIMARY KEY, rules_sha256 TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS enterprise_file_action_commits(
        operation_id TEXT PRIMARY KEY, action TEXT NOT NULL, file_id TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS enterprise_maintenance_commits(
        operation_id TEXT PRIMARY KEY, action TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS enterprise_cli_registration_commits(
        operation_id TEXT PRIMARY KEY, kind TEXT NOT NULL, path TEXT NOT NULL, root TEXT NOT NULL,
        top_level INTEGER NOT NULL, files TEXT NOT NULL, old_exclusion_root TEXT);
        CREATE TABLE IF NOT EXISTS enterprise_online_files(
        source TEXT NOT NULL REFERENCES online_sources(id) ON DELETE CASCADE,
        relative TEXT NOT NULL,
        file_id TEXT NOT NULL REFERENCES managed_files(id),
        revision INTEGER NOT NULL,
        sha256 TEXT NOT NULL,
        PRIMARY KEY(source,relative));
        CREATE TABLE IF NOT EXISTS enterprise_artifact_files(
        job_id TEXT NOT NULL,
        relative TEXT NOT NULL,
        file_id TEXT NOT NULL REFERENCES managed_files(id),
        revision INTEGER NOT NULL,
        sha256 TEXT NOT NULL,
        PRIMARY KEY(job_id,relative));
        CREATE TABLE IF NOT EXISTS enterprise_artifact_deletions(
        file_id TEXT PRIMARY KEY REFERENCES managed_files(id),
        revision INTEGER NOT NULL,
        sha256 TEXT NOT NULL,
        original TEXT NOT NULL,
        backup TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS enterprise_note_dependencies(
        file_id TEXT PRIMARY KEY REFERENCES managed_files(id),
        revision INTEGER NOT NULL,
        sources TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS enterprise_conversations(
        id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
        member_id TEXT NOT NULL,
        sources TEXT NOT NULL,
        version INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS enterprise_member_chat ON enterprise_conversations(member_id);")?;
    Ok(())
}

#[derive(Deserialize)]
struct Corpus {
    villages: Vec<CorpusTenant>,
}

#[derive(Deserialize)]
struct CorpusTenant {
    village: String,
    tenant_id: Uuid,
    directories: Vec<PathBuf>,
    files: Vec<CorpusFile>,
}

#[derive(Deserialize)]
struct CorpusFile {
    path: PathBuf,
    size: u64,
    sha256: String,
}

fn manifest_path(path: &Path) -> Result<()> {
    ensure!(!path.as_os_str().is_empty(), "清单内的相对路径为空");
    for part in path.components() {
        let Component::Normal(part) = part else {
            return Err(control::invalid());
        };
        component(part.to_str().ok_or_else(control::invalid)?)?;
    }
    Ok(())
}

/// Register pre-positioned originals from an operator-supplied manifest.
pub fn import_manifest(root: &Path, manifest: &Path, owner: &str) -> Result<usize> {
    let control = Control::open(root)?;
    let corpus: Corpus = serde_json::from_slice(&fs::read(manifest)?)?;
    let mut registered = 0;
    for tenant in corpus.villages {
        let name = component(&tenant.village)?;
        let id = tenant.tenant_id.to_string();
        let data = mode::tenant_path(&control.data, &id)?;
        let library = data.join("web-library").join(name);
        checked_directory(&library)?;
        let mut folders = BTreeSet::from([PathBuf::new()]);
        for folder in &tenant.directories {
            manifest_path(folder)?;
            checked_directory(&library.join(folder))?;
            folders.extend(folder.ancestors().map(Path::to_owned));
        }
        for file in &tenant.files {
            manifest_path(&file.path)?;
            let target = library.join(&file.path);
            ensure!(
                target.symlink_metadata()?.is_file()
                    && target.canonicalize()? == target
                    && target.metadata()?.len() == file.size
                    && checksum(&target)? == file.sha256,
                "清单原件校验失败：{}",
                file.path.display()
            );
            folders.extend(
                file.path
                    .parent()
                    .expect("relative path has a parent")
                    .ancestors()
                    .map(Path::to_owned),
            );
        }
        control.create_tenant(tenant.tenant_id, name, owner)?;
        let store = Store::open_enterprise(&data, &id)?;
        let mut order: Vec<_> = folders.into_iter().collect();
        order.sort_by_key(|path| path.components().count());
        control.write(|db| {
            let (user,member):(String,String)=db.query_row("SELECT u.id,m.id FROM users u JOIN tenant_members m ON m.user_id=u.id
                WHERE m.tenant_id=? AND m.role='owner' AND m.state='active' AND u.enabled=1 AND u.login_key=?",
                params![id,owner.trim().to_lowercase()],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or_else(control::denied)?;
            let mut ids:HashMap<PathBuf,String>=HashMap::new();
            for relative in &order {
                let parent=relative.parent().and_then(|path|ids.get(path));
                let name=relative.file_name().and_then(|name|name.to_str()).unwrap_or(name);
                let existing=db.query_row("SELECT id,state FROM folders WHERE tenant_id=? AND parent_id IS ?
                    AND storage_name=? AND state<>'deleted'",params![id,parent,name],
                    |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?;
                let folder=if let Some((folder,state))=existing {
                    ensure!(state=="active","清单目录尚未就绪");
                    folder
                } else {
                    let folder=control::id();
                    db.execute("INSERT INTO folders(id,tenant_id,parent_id,name,storage_name,state,created_by,permission_mode)
                        VALUES(?,?,?,?,?,'active',?,?)",params![folder,id,parent,name,name,user,
                        if parent.is_some(){"inherit"}else{"custom"}])?;
                    if parent.is_none() {
                        assign(db,&id,&folder,&Grant {member_id:Some(member.clone()),level:3})?;
                    }
                    folder
                };
                ids.insert(relative.clone(),folder);
            }
            let mut connection=store.connection();
            let tx=connection.transaction()?;
            for file in &tenant.files {
                let path=store::path_text(&library.join(&file.path))?;
                let parent=ids.get(file.path.parent().expect("valid relative path")).context("清单目录不存在")?;
                let existing=tx.query_row("SELECT folder_id,sha256,state FROM managed_files WHERE path=? AND state<>'deleted'",
                    [&path],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
                if let Some((folder,hash,state))=existing {
                    ensure!(folder==*parent && hash==file.sha256 && state=="active","清单与现有登记不符");
                    continue;
                }
                let name=file.path.file_name().and_then(|name|name.to_str()).context("清单文件名无效")?;
                tx.execute("INSERT INTO managed_files(id,folder_id,name,path,sha256,revision,state,uploaded_by)
                    VALUES(?,?,?,?,?,1,'active',?)",params![control::id(),parent,name,path,file.sha256,user])?;
            }
            control::require_governance(db,&id)?;
            control::bump_acl(db,&id)?;
            control::audit(db,Some(&id),None,&control::id(),"manifest_registered",&id)?;
            tx.commit()?;
            Ok(())
        })?;
        store.add_root(&library)?;
        registered += tenant.files.len();
    }
    Ok(registered)
}
