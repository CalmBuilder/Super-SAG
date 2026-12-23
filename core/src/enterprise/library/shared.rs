// Foreign data stays in the owner's store. Only browser reads opt in to this view.
use super::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Destination {
    pub url: String,
    pub model: String,
    pub proxy: String,
}

impl Destination {
    pub(crate) fn validate(&self) -> Result<()> {
        let url = reqwest::Url::parse(&self.url).map_err(|_| control::invalid())?;
        if self.model.trim().is_empty()
            || self.model.len() > 256
            || self.url.len() > 2048
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.as_str() != self.url
            || !(url.scheme() == "https"
                || url.scheme() == "http"
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
        {
            return Err(control::invalid());
        }
        if self.proxy != "direct" {
            let p = reqwest::Url::parse(&self.proxy).map_err(|_| control::invalid())?;
            if !matches!(p.scheme(), "http" | "https" | "socks5" | "socks5h")
                || p.host_str().is_none()
                || !p.username().is_empty()
                || p.password().is_some()
                || p.query().is_some()
                || p.fragment().is_some()
                || !matches!(p.path(), "" | "/")
                || self.proxy.len() > 512
            {
                return Err(control::invalid());
            }
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Route {
    organization: String,
    organization_version: i64,
    share: String,
    share_version: i64,
    source_membership: String,
    recipient_membership: String,
    source_acl: i64,
    recipient_acl: i64,
    models: Vec<Destination>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Binding {
    pub tenant: String,
    recipient: String,
    folder: String,
    original: String,
    routes: Vec<Route>,
}
#[derive(Clone)]
pub(crate) struct Remote {
    pub proof: Binding,
    revision: i64,
    hash: String,
    pub service: Arc<Service>,
}

type Paths = BTreeMap<String, BTreeMap<String, Vec<Route>>>;

fn paths(db: &Connection, actor: &Scope) -> Result<Paths> {
    if actor.api_key_id.is_some() || actor.session.digest.starts_with("online:") {
        return Err(control::denied());
    }
    // Every allowed role has viewer capability. Higher roles cannot raise the share ceiling.
    let mut stmt=db.prepare("SELECT s.source_tenant_id,r.folder_id,o.id,o.version,s.id,s.version,a.id,b.id,t.acl_version,s.model_policy
        FROM organization_tenant_members b
        JOIN organizations o ON o.id=b.organization_id
        JOIN folder_shares s ON s.organization_id=o.id
        JOIN organization_tenant_members a ON a.id=s.source_membership_id AND a.organization_id=o.id AND a.tenant_id=s.source_tenant_id
        JOIN tenants t ON t.id=s.source_tenant_id
        JOIN folder_share_scope r ON r.share_id=s.id AND r.source_tenant_id=t.id
        JOIN folders f ON f.tenant_id=t.id AND f.id=r.folder_id
        WHERE b.tenant_id=?1 AND b.role IN ('viewer','editor','admin') AND t.id!=?1
        AND t.state='active' AND f.state='active' AND a.role IN ('editor','admin')
        AND s.state='active' AND s.permission='viewer' ORDER BY s.id")?;
    let mut result = Paths::new();
    let mut rows = stmt.query([&actor.tenant_id])?;
    while let Some(r) = rows.next()? {
        let tenant: String = r.get(0)?;
        let models: Vec<Destination> = serde_json::from_str(&r.get::<_, String>(9)?)?;
        for destination in &models {
            destination.validate()?;
        }
        result
            .entry(tenant)
            .or_default()
            .entry(r.get(1)?)
            .or_default()
            .push(Route {
                organization: r.get(2)?,
                organization_version: r.get(3)?,
                share: r.get(4)?,
                share_version: r.get(5)?,
                source_membership: r.get(6)?,
                recipient_membership: r.get(7)?,
                source_acl: r.get(8)?,
                recipient_acl: actor.acl_version,
                models,
            });
    }
    result.retain(|tenant, _| control::file_operations_ready(db, tenant, "", None).is_ok());
    Ok(result)
}

pub(super) fn note(path: &Path) -> bool {
    use std::io::Read;
    let mut buf = [0; 64];
    match fs::File::open(path).and_then(|mut f| f.read(&mut buf)) {
        Ok(n) => crate::notes::is_note(&String::from_utf8_lossy(&buf[..n])),
        Err(_) => true,
    }
}

impl Library {
    pub(crate) fn shared_access(&self, control: &Control, caller: &Scope) -> Result<SearchAccess> {
        let grants = control.read_browser_snapshot(caller, paths)?;
        let mut access = SearchAccess::default();
        for (tenant, folders) in grants {
            let service = self.tenant_service(control, &tenant)?;
            let root = service.data_dir.join("web-library");
            let tree =
                control.read_browser_snapshot(caller, |db, _| Tree::for_member(db, &tenant, ""))?;
            let mut allowed = HashMap::new();
            for id in folders.keys() {
                let path = tree.path(&root, id)?;
                if path.canonicalize().ok().as_ref() == Some(&path)
                    && !service.store.is_excluded(&path)?
                {
                    allowed.insert(id.as_str(), path);
                }
            }
            let mut foreign = SearchAccess::default();
            Self::collect_files(&service, &allowed, &mut foreign, true)?;
            for doc in foreign.indexed {
                let path = &foreign.documents[&doc];
                let mut file = foreign.files[path].clone();
                let indexed = &foreign.document_hashes[&file.id];
                let proof = Binding {
                    tenant: tenant.clone(),
                    recipient: caller.tenant_id.clone(),
                    original: file.id.clone(),
                    folder: file.folder_id.clone(),
                    routes: folders[&file.folder_id].clone(),
                };
                file.id = format!(
                    "shared-{}",
                    control::digest(&serde_json::to_string(&(
                        &proof,
                        file.revision,
                        &file.sha256,
                        indexed
                    ))?)
                );
                access.shared.insert(
                    file.id.clone(),
                    Remote {
                        proof,
                        revision: file.revision,
                        hash: file.sha256.clone(),
                        service: service.clone(),
                    },
                );
                access
                    .document_hashes
                    .insert(file.id.clone(), indexed.clone());
                access.names.insert(path.clone(), file.name.clone());
                access.documents.insert(doc.clone(), path.clone());
                access.indexed.push(doc);
                access.files.insert(path.clone(), file);
            }
        }
        access.check(control, caller)?;
        Ok(access)
    }

    pub(crate) fn browser_access(
        &self,
        control: &Control,
        caller: &Scope,
    ) -> Result<(Arc<Service>, SearchAccess)> {
        let (service, mut access) = self.search_access(control, caller)?;
        access.extend_shared(self.shared_access(control, caller)?);
        Ok((service, access))
    }
}

impl SearchAccess {
    pub(crate) fn extend_shared(&mut self, mut other: Self) {
        self.documents.extend(other.documents);
        self.indexed.append(&mut other.indexed);
        self.document_hashes.extend(other.document_hashes);
        self.names.extend(other.names);
        self.files.extend(other.files);
        self.shared.extend(other.shared);
    }
    // The browser can invalidate an open reader without loading any document
    // or exposing the approval destinations in the routing data.
    pub(crate) fn shared_version(control: &Control, caller: &Scope) -> Result<String> {
        control.read_browser_snapshot(caller, |db, actor| {
            Self::version_for(actor, &paths(db, actor)?)
        })
    }
    fn version_for(actor: &Scope, grants: &Paths) -> Result<String> {
        Ok(control::digest(&serde_json::to_string(&(
            actor.acl_version,
            grants,
        ))?))
    }

    pub(crate) fn shared_list(&self, control: &Control, caller: &Scope) -> Result<Value> {
        control.read_browser_snapshot(caller, |db, actor| {
            let grants = paths(db, actor)?;
            self.check_paths(&grants,actor)?;
            let mut files = Vec::new();
            let mut labels = HashMap::new();
            let mut label = db.prepare("SELECT t.name,f.name,o.name,m.role FROM tenants t
                JOIN folders f ON f.tenant_id=t.id
                JOIN organizations o ON o.id=?3
                JOIN organization_tenant_members m ON m.organization_id=o.id
                WHERE t.id=?1 AND f.id=?2 AND m.id=?4 AND m.tenant_id=?5")?;
            for file in self.files.values() {
                let proof = &self.shared[&file.id].proof;
                let key = (&proof.tenant,&proof.folder);
                let details = if let Some(cached) = labels.get(&key) {
                    cached
                } else {
                    let mut via = Vec::new();
                    let mut names = None;
                    for route in &proof.routes {
                        let (department,folder,org,role):(String,String,String,String) = label.query_row(
                            params![proof.tenant,proof.folder,route.organization,route.recipient_membership,actor.tenant_id],
                            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
                        names = Some((department,folder));
                        via.push(json!({"name":org,"role":role}));
                    }
                    let (department,folder) = names.ok_or_else(control::stale)?;
                    labels.entry(key).or_insert((department,folder,via))
                };
                files.push(json!({"file_id":file.id,"name":file.name,
                    "source_tenant_id":proof.tenant,"source_name":details.0,"folder_name":details.1,
                    "organizations":details.2,"revision":file.revision,
                    "indexed_sha256":self.document_hashes[&file.id],"can_download_original":false}));
            }
            files.sort_by_key(|v| (v["name"].to_string(), v["file_id"].to_string()));
            if files.is_empty() {return Ok(json!({"files":files}))}
            Ok(json!({"files":files,"version":Self::version_for(actor,&grants)?}))
        })
    }
    pub(crate) fn is_shared(id: &str) -> bool {
        id.starts_with("shared-")
    }
    pub(crate) fn proof(&self, id: &str) -> Option<Binding> {
        self.shared.get(id).map(|r| r.proof.clone())
    }
    pub(crate) fn check_db(&self, db: &Connection, scope: &Scope) -> Result<()> {
        if self.shared.is_empty() {
            return Ok(());
        }
        self.check_paths(&paths(db, scope)?, scope)
    }
    fn check_paths(&self, current: &Paths, scope: &Scope) -> Result<()> {
        for r in self.shared.values() {
            let b = &r.proof;
            if b.recipient != scope.tenant_id
                || current.get(&b.tenant).and_then(|p| p.get(&b.folder)) != Some(&b.routes)
            {
                return Err(control::stale());
            }
        }
        Ok(())
    }
    pub(crate) fn check(&self, control: &Control, caller: &Scope) -> Result<()> {
        control.read_scoped(caller, |db, s| self.check_db(db, s))
    }
    // Recheck the owner's live revision at the stream boundary, without hashing
    // an entire file on every token. Full content checks still precede each send.
    pub(crate) fn check_revisions(&self) -> Result<()> {
        for (id, remote) in &self.shared {
            let db = remote.service.store.connection();
            let mut stmt = db.prepare_cached(
                "SELECT 1 FROM managed_files f
                JOIN enterprise_documents e ON e.file_id=f.id AND e.revision=f.revision
                JOIN documents d ON d.id=e.document_id
                WHERE f.id=? AND f.folder_id=? AND f.state='active'
                AND f.revision=? AND f.sha256=? AND d.hash=?",
            )?;
            if !stmt.exists(params![
                remote.proof.original,
                remote.proof.folder,
                remote.revision,
                remote.hash,
                self.document_hashes[id]
            ])? {
                return Err(control::stale());
            }
        }
        Ok(())
    }
    pub(crate) fn verify_bytes(&self) -> Result<()> {
        if self.shared.is_empty() {
            return Ok(());
        }
        for (doc, path) in &self.documents {
            let f = &self.files[path];
            if let Some(remote) = self.shared.get(&f.id) {
                let mut original = f.clone();
                original.id = remote.proof.original.clone();
                let valid =
                    indexed_document(&remote.service.store, &original)?.is_some_and(|(d, h)| {
                        &d == doc
                            && self.document_hashes.get(&f.id) == Some(&h)
                            && checksum(Path::new(doc)).is_ok_and(|x| x == h)
                    });
                if !valid || !checksum(&f.path).is_ok_and(|x| x == f.sha256) {
                    return Err(control::stale());
                }
            }
        }
        Ok(())
    }
    pub(crate) fn allows(&self, dest: &Destination) -> bool {
        self.shared.values().all(|r| {
            r.proof
                .routes
                .iter()
                .any(|route| route.models.contains(dest))
        })
    }
    pub(crate) fn by_store(&self) -> BTreeMap<String, Vec<String>> {
        let mut groups = BTreeMap::<String, Vec<String>>::new();
        for doc in &self.indexed {
            let f = &self.files[&self.documents[doc]];
            let tenant = self
                .shared
                .get(&f.id)
                .map(|r| r.proof.tenant.clone())
                .unwrap_or_default();
            groups.entry(tenant).or_default().push(doc.clone());
        }
        groups
    }
    pub(crate) fn store_for(&self, doc: &str) -> Option<&Arc<Service>> {
        self.shared
            .get(&self.files[&self.documents[doc]].id)
            .map(|r| &r.service)
    }
    pub(crate) fn history_scope(
        &self,
        history: &[Vec<SourceRevision>],
        selected: Option<&Self>,
    ) -> Self {
        // Keep local-only turns on the original path, without another corpus clone.
        if self.shared.is_empty() {
            return Self::default();
        }
        let mut ids: HashSet<_> = history
            .iter()
            .flatten()
            .filter(|s| s.shared.is_some())
            .map(|s| s.file_id.clone())
            .collect();
        if let Some(access) = selected {
            ids.extend(access.shared.keys().cloned());
        }
        if ids.is_empty() {
            return Self::default();
        }
        let mut used = Self::default();
        for (doc, path) in &self.documents {
            let file = &self.files[path];
            if !ids.contains(&file.id) || !self.shared.contains_key(&file.id) {
                continue;
            }
            used.shared
                .insert(file.id.clone(), self.shared[&file.id].clone());
            used.files.insert(path.clone(), file.clone());
            used.documents.insert(doc.clone(), path.clone());
            used.document_hashes
                .insert(file.id.clone(), self.document_hashes[&file.id].clone());
        }
        used
    }
}

impl SearchAccess {
    // Unscoped browser requests keep their historical local-only scope.
    pub(crate) fn local_only(&mut self) {
        if self.shared.is_empty() {
            return;
        }
        self.files.retain(|_, f| !self.shared.contains_key(&f.id));
        self.documents.retain(|_, p| self.files.contains_key(p));
        self.indexed.retain(|p| self.documents.contains_key(p));
        self.document_hashes
            .retain(|id, _| !self.shared.contains_key(id));
        self.names
            .retain(|p, _| self.files.contains_key(p) || self.folders.contains_key(p));
        self.shared.clear();
    }
    pub(crate) fn only_ids(&mut self, ids: &HashSet<String>) {
        self.files.retain(|_, f| ids.contains(&f.id));
        self.documents.retain(|_, p| self.files.contains_key(p));
        self.indexed.retain(|p| self.documents.contains_key(p));
        self.document_hashes.retain(|id, _| ids.contains(id));
        self.names.retain(|p, _| self.files.contains_key(p));
        self.folders.clear();
        self.shared.retain(|id, _| ids.contains(id));
    }
    pub(crate) fn check_history(
        &self,
        db: &Connection,
        scope: &Scope,
        sources: &[Vec<SourceRevision>],
    ) -> Result<()> {
        if !sources.iter().flatten().any(|s| s.shared.is_some()) {
            return Ok(());
        }
        let used = self.history_scope(sources, None);
        used.check_db(db, scope)?;
        used.verify_bytes()
    }
}
