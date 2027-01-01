//! Resolve exactly one approved source directory. No path/summary tickets escape.
use super::*;
use control::delegation::{self, Delegated};
use rusqlite::{Connection, OpenFlags};
use sag_protocol::types::QuickSearchHit;
use serde_json::{json, Value};

#[derive(Serialize, Deserialize, Clone)]
struct Proof {
    file: String,
    revision: i64,
    original: String,
    indexed: String,
    start: usize,
    end: usize,
    line: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    scope_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    evidence_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Validate {
    purpose: String,
    evidence_ids: Vec<String>,
    target: Option<shared::Destination>,
}
fn input<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| control::invalid())
}

struct Directory {
    service: Arc<Service>,
    access: SearchAccess,
}
impl Directory {
    fn open(lib: &Library, c: &Control, a: &Delegated) -> Result<Self> {
        let p = &a.permit;
        let service = lib.tenant_service(c, &p.source)?;
        let root = service.data_dir.join("web-library");
        let path = c.read(|db| Tree::for_member(db, &p.source, "")?.path(&root, &p.folder))?;
        if path.canonicalize().ok().as_ref() != Some(&path) || service.store.is_excluded(&path)? {
            return Err(control::denied());
        }
        let mut access = SearchAccess::default();
        Library::collect_files(
            &service,
            &HashMap::from([(p.folder.as_str(), path)]),
            &mut access,
            true,
        )?;
        let ids = access.document_hashes.keys().cloned().collect();
        access.only_ids(&ids);
        Ok(Self { service, access })
    }
    fn locate(&self, p: &Proof) -> Result<(&ManagedFile, String)> {
        let f = self
            .access
            .files
            .values()
            .find(|f| f.id == p.file)
            .ok_or_else(control::stale)?;
        if f.revision != p.revision || f.sha256 != p.original {
            return Err(control::stale());
        }
        let (path, hash) = indexed_document(&self.service.store, f)?.ok_or_else(control::stale)?;
        if hash != p.indexed {
            return Err(control::stale());
        }
        Ok((f, path))
    }

    // Hash outside the control transaction. A separate read-only connection and
    // final file identities avoid taking the store mutex under the control lock.
    fn verify(
        &self,
        proofs: &[Proof],
        stop: &tokio_util::sync::CancellationToken,
    ) -> Result<Delivery> {
        let path = self
            .service
            .store
            .connection()
            .path()
            .map(str::to_owned)
            .ok_or_else(control::stale)?;
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::ZERO)?;
        let mut checks = Delivery {
            db,
            files: vec![],
            metadata: HashMap::new(),
        };
        for proof in proofs {
            let (f, index) = self.locate(proof)?;
            if shared::note(&f.path) {
                return Err(control::stale());
            }
            for (path, expected) in [
                (&f.path, &proof.original),
                (&PathBuf::from(&index), &proof.indexed),
            ] {
                if !checks.metadata.contains_key(path) {
                    let (hash, meta) = checksum_prepositioned(path, stop, || Ok(()))
                        .map_err(|_| control::stale())?;
                    if &hash != expected {
                        return Err(control::stale());
                    }
                    checks.metadata.insert(path.clone(), meta);
                }
            }
            checks.files.push((f.clone(), index, proof.indexed.clone()));
        }
        Ok(checks)
    }
    fn search(
        &self,
        a: &Delegated,
        s: Search,
        checked: &mut Vec<Proof>,
        stop: &tokio_util::sync::CancellationToken,
    ) -> Result<(Value, Vec<(String, Proof)>)> {
        if a.permit.id != s.scope_id {
            return Err(control::missing());
        }
        if s.query.trim().is_empty() || s.query.chars().count() > 2000 {
            return Err(control::invalid());
        }
        let x = &self.access;
        if x.documents.is_empty() {
            return Ok((json!({"hits":[]}), vec![]));
        }
        let versions = x
            .documents
            .iter()
            .map(|(d, path)| {
                (
                    path.as_str(),
                    d.as_str(),
                    x.document_hashes[&x.files[path].id].as_str(),
                )
            })
            .collect::<Vec<_>>();
        let page = self.service.store.quick_page_with_access(
            &s.query,
            &[],
            1,
            stop,
            Some((&x.names, &versions)),
        )?;
        let mut hits = vec![];
        let mut proofs = vec![];
        for hit in page.hits.into_iter().take(10) {
            match hit {
                QuickSearchHit::Entry(e) => {
                    let f = x.files.get(&e.path).ok_or_else(control::stale)?;
                    checked.push(Proof::file(f, &x.document_hashes[&f.id]));
                    hits.push(json!({"name":f.name}))
                }
                QuickSearchHit::Candidate(h) => {
                    let f = x
                        .files
                        .get(h.source_path.as_ref().unwrap_or(&h.path))
                        .ok_or_else(control::stale)?;
                    if x.document_hashes[&f.id] != h.hash {
                        return Err(control::stale());
                    }
                    checked.push(Proof::file(f, &h.hash));
                    let mut hit = json!({"name":f.name});
                    if a.permit.evidence {
                        if let Some(span) = h.source_spans.first() {
                            let proof = Proof {
                                file: f.id.clone(),
                                revision: f.revision,
                                original: f.sha256.clone(),
                                indexed: h.hash,
                                start: span.start_byte,
                                end: span.end_byte,
                                line: span.start_line,
                            };

                            let id = control::id();
                            hit["evidence_id"] = json!(id);
                            proofs.push((id, proof));
                        }
                    }
                    hits.push(hit)
                }
            }
        }
        Ok((json!({"hits":hits}), proofs))
    }
}
impl Proof {
    fn file(f: &ManagedFile, indexed: &str) -> Self {
        Self {
            file: f.id.clone(),
            revision: f.revision,
            original: f.sha256.clone(),
            indexed: indexed.into(),
            start: 0,
            end: 0,
            line: 0,
        }
    }
}

struct Delivery {
    db: Connection,
    files: Vec<(ManagedFile, String, String)>,
    metadata: HashMap<PathBuf, fs::Metadata>,
}
impl Delivery {
    fn confirm(&self, folder: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        let mut stmt=tx.prepare_cached("SELECT 1 FROM managed_files f
          JOIN enterprise_documents e ON e.file_id=f.id AND e.revision=f.revision
          JOIN documents d ON d.id=e.document_id
          WHERE f.id=? AND f.folder_id=? AND f.state='active' AND f.revision=? AND f.sha256=?
          AND f.path=? AND f.name=? AND d.path=? AND d.hash=?
          AND (d.path=f.path AND d.hash=f.sha256 OR EXISTS(
           SELECT 1 FROM conversions c WHERE c.source=f.path AND substr(c.source_hash,-64)=f.sha256
             AND c.output=d.path AND c.output_hash=d.hash AND c.valid=1))
          AND NOT EXISTS(SELECT 1 FROM root_exclusions r WHERE r.path=f.path OR instr(f.path,r.path||?)=1)")?;
        for (f, index, hash) in &self.files {
            if !stmt.exists(params![
                f.id,
                folder,
                f.revision,
                f.sha256,
                store::path_text(&f.path)?,
                f.name,
                index,
                hash,
                std::path::MAIN_SEPARATOR.to_string()
            ])? {
                return Err(control::stale());
            }
        }
        for (path, before) in &self.metadata {
            let after = path.symlink_metadata().map_err(|_| control::stale())?;
            if !after.is_file()
                || after.len() != before.len()
                || before.modified()? != after.modified()?
                || path.canonicalize()? != *path
            {
                return Err(control::stale());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if after.dev() != before.dev()
                    || after.ino() != before.ino()
                    || after.ctime() != before.ctime()
                    || after.ctime_nsec() != before.ctime_nsec()
                {
                    return Err(control::stale());
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn execute(
    lib: &Library,
    c: &Control,
    key: &str,
    a: &Delegated,
    op: &'static str,
    args: Value,
    request: &str,
    stop: &tokio_util::sync::CancellationToken,
) -> Result<Value> {
    let mut checked = vec![];
    let dir = match op {
        "knowledge_search" | "knowledge_evidence" | "knowledge_validate" => {
            Some(Directory::open(lib, c, a)?)
        }
        _ => None,
    };
    let mut issued = vec![];
    let mut chars = 0;
    let result = match op {
        "me" => a.identity(),
        "knowledge_scopes" => json!({"scopes":[a.permit.public()]}),
        "knowledge_search" => {
            let dir = dir.as_ref().ok_or_else(control::stale)?;
            let (v, p) = dir.search(a, input(args)?, &mut checked, stop)?;
            issued = p;
            v
        }
        "knowledge_evidence" | "knowledge_validate" => {
            if !a.permit.evidence {
                return Err(control::denied());
            }
            let fetch = op == "knowledge_evidence";
            let v = if fetch {
                Validate {
                    purpose: "read".into(),
                    evidence_ids: vec![input::<Evidence>(args)?.evidence_id],
                    target: None,
                }
            } else {
                input(args)?
            };
            match v.purpose.as_str() {
                "read" if v.target.is_none() => {}
                "save" if a.permit.save && v.target.is_none() => {}
                "forward"
                    if v.target.is_some()
                        && serde_json::to_string(&v.target)? == a.permit.target => {}
                _ => return Err(control::denied()),
            }
            if !(1..=10).contains(&v.evidence_ids.len()) {
                return Err(control::invalid());
            }
            let dir = dir.as_ref().ok_or_else(control::stale)?;
            let mut result = json!({"valid":true,"purpose":v.purpose});
            for id in v.evidence_ids {
                let raw: String = c.read(|db| {
                    Ok(db
                        .query_row(
                            "SELECT proof FROM access_evidence WHERE id=? AND flow=?",
                            params![id, a.id],
                            |r| r.get(0),
                        )
                        .optional()?
                        .ok_or_else(control::missing)?)
                })?;
                let proof: Proof = serde_json::from_str(&raw)?;
                let (_, path) = dir.locate(&proof)?;
                checked.push(proof.clone());
                if fetch {
                    let doc = dir.service.store.document(Path::new(&path))?;
                    if doc.hash != proof.indexed {
                        return Err(control::stale());
                    }
                    let text = doc
                        .body
                        .get(proof.start..proof.end)
                        .ok_or_else(control::stale)?;
                    let content: String = text.chars().take(1024).collect();
                    chars = content.chars().count();
                    result = json!({"evidence_id":id,"content":content,"revision":proof.revision,"sha256":proof.original,"indexed_sha256":proof.indexed,"start_line":proof.line,"truncated":text.len()!=content.len()});
                }
            }
            result
        }
        _ => return Err(control::missing()),
    };
    #[cfg(feature = "test-fault-injection")]
    if !checked.is_empty() {
        if let Some(marker) = std::env::var_os("SAG_TEST_DELEGATION_BARRIER") {
            let marker = Path::new(&marker);
            if marker.exists() {
                std::fs::write(marker.with_extension("ready"), b"ready")?;
                for _ in 0..500 {
                    if !marker.exists() || stop.is_cancelled() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                if marker.exists() {
                    return Err(control::stale());
                }
            }
        }
    }
    let delivery = dir.as_ref().map(|d| d.verify(&checked, stop)).transpose()?;
    c.write(|db| {
        if stop.is_cancelled() {
            return Err(control::stale());
        }
        if let Some(files) = delivery {
            files.confirm(&a.permit.folder)?;
        }
        delegation::deliver(db, key, a, request, op, chars)?;
        for (id, p) in issued {
            db.execute(
                "INSERT INTO access_evidence(id,flow,proof) VALUES(?,?,?)",
                params![id, a.id, serde_json::to_string(&p)?],
            )?;
        }
        if stop.is_cancelled() {
            return Err(control::stale());
        }
        Ok(result)
    })
}
