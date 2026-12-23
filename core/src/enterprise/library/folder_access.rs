use super::*;

impl Library {
    /// Explain one visible folder without returning other grants or hidden ancestors.
    pub(crate) fn folder_access(
        &self,
        control: &Control,
        caller: &Scope,
        folder: &str,
        member: Option<&str>,
    ) -> Result<serde_json::Value> {
        control.read_browser_snapshot(caller, |db, scope| {
            let actor = Tree::load(db, scope)?;
            let target = member.unwrap_or(&scope.member_id);
            let tree = if target == scope.member_id {
                actor.permit(folder, 1)?;
                actor
            } else {
                // Check the caller's scope before looking up any other identity.
                actor.permit(folder, 3)?;
                active_member(db, &scope.tenant_id, target)?;
                Tree::for_member(db, &scope.tenant_id, target)?
            };
            let source = tree.permission_source(folder)?.ok_or_else(control::missing)?;
            let level = tree.level(folder)?;
            let (direct, everyone): (Option<i64>, Option<i64>) = db.query_row(
                "SELECT MAX(CASE WHEN member_id=?3 THEN level END),
                        MAX(CASE WHEN principal='tenant_all' THEN level END)
                 FROM folder_permissions WHERE tenant_id=?1 AND folder_id=?2
                 AND (member_id=?3 OR principal='tenant_all')",
                params![scope.tenant_id, source.id, target],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            Ok(serde_json::json!({
                "acl_version": scope.acl_version,
                "level": level,
                "source_name": source.name,
                "inherited": source.id != folder,
                "direct": direct,
                "tenant_all": everyone,
            }))
        })
    }
}
