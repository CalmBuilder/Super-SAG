use super::*;
use serde_json::{json, Value};

impl Tree {
    /// Follow inheritance from the selected folder even if it inherits its own grant.
    /// Managing a separate child does not fold that child's subtree into this selection.
    pub(super) fn shared_folder_ids<'a>(&'a self, root: &'a str) -> Result<BTreeSet<&'a str>> {
        self.permit(root, 3)?;
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for folder in self.folders.values().filter(|f| !f.custom) {
            if let Some(parent) = folder.parent_id.as_deref() {
                children.entry(parent).or_default().push(&folder.id);
            }
        }
        let mut pending = vec![root];
        let mut included = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !included.insert(id) {
                return Err(control::conflict());
            }
            if let Some(next) = children.remove(id) {
                pending.extend(next);
            }
        }
        Ok(included)
    }
}

impl Library {
    /// Preview only. No access grant is minted or accepted here.
    pub(crate) fn share_preview(
        &self,
        control: &Control,
        caller: &Scope,
        folder: &str,
        organization: &str,
    ) -> Result<Value> {
        control.read_browser_snapshot(caller, |db, actor| {
            let tree = Tree::load(db, actor)?;
            let folders = tree.shared_folder_ids(folder)?;
            let (version, recipients) =
                control::organizations::share_audience(db, actor, organization)?;
            let mut preview = json!({
                "folder_id": folder,
                "folder_ids": folders,
                "organization_id": organization,
                "organization_version": version,
                "acl_version": actor.acl_version,
                "permission": "viewer",
                "can_confirm": recipients.is_some(),
            });
            if let Some(tenants) = recipients {
                preview["recipients"] = Value::Array(tenants);
            }
            Ok(preview)
        })
    }
}
