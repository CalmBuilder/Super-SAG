use super::{control::Scope, Control};
use anyhow::Result;
use std::path::Path;
use uuid::Uuid;

const PASSWORD: &str = "fixture-passphrase";

fn setup(path: &Path) -> Result<(Control, String)> {
    let tenant = Control::initialize(path, "owner", PASSWORD, "知识库 A", None)?;
    assert_eq!(
        tenant,
        Control::initialize(path, "owner", PASSWORD, "知识库 A", None)?
    );
    Ok((Control::open(path)?, tenant))
}

fn select(control: &Control, token: &str, tenant: &str) -> Result<Scope> {
    let session = control.session(token)?;
    control.switch(&session, tenant, session.scope_version)?;
    let selected = control.session(token)?;
    control.scope(&selected, tenant, selected.scope_version)
}

#[test]
fn online_job_identity_tracks_membership_and_cannot_be_used_as_a_cookie() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (control, tenant) = setup(&temp.path().join("enterprise"))?;
    control.add_user("sync-admin", PASSWORD)?;
    let owner_token = control.sign_in("owner", PASSWORD)?;
    let owner = select(&control, &owner_token, &tenant)?;
    let member = control.invite(&owner, "sync-admin", "invite-sync")?;
    let admin_token = control.sign_in("sync-admin", PASSWORD)?;
    control.accept(&control.session(&admin_token)?, &member, "accept-sync")?;
    let owner = select(&control, &owner_token, &tenant)?;
    control.edit_member(&owner, &member, "admin", Some(owner.acl_version), "promote-sync")?;
    let owner = select(&control, &owner_token, &tenant)?;
    let admin = select(&control, &admin_token, &tenant)?;
    let folder = Uuid::new_v4().to_string();
    let job = Uuid::new_v4().to_string();
    control.write(|db| {
        db.execute("INSERT INTO folders(id,tenant_id,parent_id,name,storage_name,state,created_by,permission_mode)
            VALUES(?,?,NULL,'测试资料','测试资料','active',?,'custom')", rusqlite::params![folder,tenant,owner.session.user_id])?;
        db.execute("INSERT INTO folder_permissions(tenant_id,folder_id,principal,member_id,level) VALUES(?,?,'user',?,3)",
            rusqlite::params![tenant,folder,owner.member_id])?;
        db.execute("INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state)
            VALUES(?,?,?,?,?,'active')", rusqlite::params![job,tenant,member,admin.session.user_id,folder])?;
        Ok(())
    })?;
    let task = control.online_scope(&job)?;
    assert_eq!(task.member_id, member);
    assert_eq!(task.role, "admin");
    assert!(!task.session.is_system_admin);
    assert!(control.read_scoped(&task, |_, _| Ok(())).is_ok());
    assert!(control.session(&format!("online:{job}")).is_err());
    assert!(control.scope(&task.session, &Uuid::new_v4().to_string(), task.session.scope_version).is_err());

    let owner = select(&control, &owner_token, &tenant)?;
    control.edit_member(&owner, &member, "member", Some(owner.acl_version), "demote-sync")?;
    assert!(control.online_scope(&job).is_err());
    let owner = select(&control, &owner_token, &tenant)?;
    control.edit_member(&owner, &member, "admin", Some(owner.acl_version), "restore-role")?;
    assert!(control.online_scope(&job).is_err());
    control.write(|db| {
        db.execute("UPDATE enterprise_online_jobs SET state='active' WHERE id=?", [&job])?;
        Ok(())
    })?;
    assert!(control.online_scope(&job).is_ok());
    control.set_user_enabled("sync-admin", false)?;
    assert!(control.online_scope(&job).is_err());
    control.set_user_enabled("sync-admin", true)?;
    assert!(control.online_scope(&job).is_err());
    Ok(())
}

#[test]
fn bootstrap_is_idempotent_and_keeps_personal_indexes_separate() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("enterprise");
    let (control, tenant) = setup(&root)?;
    // The service stores canonical tenant paths; Windows canonicalization also
    // adds its extended-path prefix, so tests must use that same representation.
    let data = root.join("tenants").join(&tenant).canonicalize()?;
    assert!(crate::store::Store::open(&data.join("sag.sqlite")).is_err());
    assert!(crate::store::Store::open_read_only(&data.join("sag.sqlite")).is_err());
    assert!(super::require_personal(&data.join("web-library/not-created")).is_err());
    assert!(super::require_personal(&root).is_err());
    let personal = temp.path().join("personal");
    let personal_store = crate::store::Store::open(&personal.join("sag.sqlite"))?;
    assert_eq!(personal_store.settings()?.index_hidden_excel_rows, Some(true));
    let store = crate::store::Store::open_enterprise(&data, &tenant)?;
    assert_eq!(store.settings()?.index_hidden_excel_rows, Some(true));
    drop(store);
    control.configure_excel(tenant.parse()?, false)?;
    let store = crate::store::Store::open_enterprise(&data, &tenant)?;
    assert_eq!(store.settings()?.index_hidden_excel_rows, Some(false));
    assert!(Control::initialize(&personal, "other", PASSWORD, "别的知识库", None).is_err());
    let owner = control.sign_in("owner", PASSWORD)?;
    let browser = control.session(&owner)?;
    assert!(browser.tenant_id.is_none());
    let caller = select(&control, &owner, &tenant)?;
    assert_eq!(caller.role, "owner");
    assert!(control.sign_in("owner", "incorrect-passphrase").is_err());
    Ok(())
}

#[test]
fn membership_confirmation_and_retirement_bind_the_exact_membership() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (control, first) = setup(&temp.path().join("enterprise"))?;
    let second = Uuid::new_v4();
    control.create_tenant(second, "知识库 B", "owner")?;
    control.add_user("reader", PASSWORD)?;
    let owner = control.sign_in("owner", PASSWORD)?;
    let actor = select(&control, &owner, &first)?;
    let invited = control.invite(&actor, "reader", "invite-a")?;
    let reader = control.sign_in("reader", PASSWORD)?;
    assert!(select(&control, &reader, &first).is_err());
    assert!(control
        .accept(&control.session(&owner)?, &invited, "wrong-user")
        .is_err());
    control.accept(&control.session(&reader)?, &invited, "confirm-a")?;
    let old = select(&control, &reader, &first)?;
    let other = select(&control, &owner, &second.to_string())?;
    let second_member = control.invite(&other, "reader", "invite-b")?;
    control.accept(&control.session(&reader)?, &second_member, "confirm-b")?;
    let other_browser = control.sign_in("reader", PASSWORD)?;
    let other_scope = select(&control, &other_browser, &second.to_string())?;
    let actor = select(&control, &owner, &first)?;
    control.edit_member(&actor, &invited, "remove", Some(actor.acl_version), "retire-a")?;
    assert!(control
        .scope(&old.session, &first, old.session.scope_version)
        .is_err());
    assert!(control
        .scope(
            &other_scope.session,
            &second.to_string(),
            other_scope.session.scope_version
        )
        .is_ok());
    let actor = select(&control, &owner, &first)?;
    let replacement = control.invite(&actor, "reader", "invite-again")?;
    assert_ne!(invited, replacement);
    control.accept(&control.session(&reader)?, &replacement, "confirm-again")?;
    let new = select(&control, &reader, &first)?;
    assert_eq!(new.member_id, replacement);
    assert!(control
        .scope(&old.session, &first, old.session.scope_version)
        .is_err());
    Ok(())
}

#[test]
fn owner_freeze_pauses_tenant_until_explicit_recovery() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (control, tenant) = setup(&temp.path().join("enterprise"))?;
    control.add_user("successor", PASSWORD)?;
    let owner = control.sign_in("owner", PASSWORD)?;
    let actor = select(&control, &owner, &tenant)?;
    assert!(control
        .edit_member(&actor, &actor.member_id, "remove", Some(actor.acl_version), "remove-owner")
        .is_err());
    let invited = control.invite(&actor, "successor", "invite")?;
    let successor = control.sign_in("successor", PASSWORD)?;
    control.accept(&control.session(&successor)?, &invited, "confirm")?;
    let before = select(&control, &successor, &tenant)?;
    assert_eq!(
        control.set_user_enabled("owner", false)?,
        vec![tenant.clone()]
    );
    assert!(control.session(&owner).is_err());
    assert!(control
        .scope(&before.session, &tenant, before.session.scope_version)
        .is_err());
    let preview = control.recovery_preview(tenant.parse()?)?;
    assert_eq!(preview["owner"]["valid"], false);
    assert_eq!(preview["missing_managers"], serde_json::json!([]));
    control.recover_tenant(tenant.parse()?, preview["acl_version"].as_i64().unwrap(), "successor", &[])?;
    let after = select(&control, &successor, &tenant)?;
    assert_eq!(after.role, "owner");
    assert!(control
        .scope(&before.session, &tenant, before.session.scope_version)
        .is_err());
    Ok(())
}

#[test]
fn system_administration_is_explicit_and_protects_governance() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (control, tenant) = setup(&temp.path().join("enterprise"))?;
    let old_token = control.sign_in("owner", PASSWORD)?;
    let old = control.session(&old_token)?;
    assert!(!old.is_system_admin);
    assert!(control.platform_users(&old).is_err());

    control.set_system_admin("owner", true)?;
    assert!(control.session(&old_token).is_err());
    let token = control.sign_in("owner", PASSWORD)?;
    let admin = control.session(&token)?;
    assert!(admin.is_system_admin && admin.tenant_id.is_none());
    assert!(control.platform_users(&admin).is_ok());
    assert!(control.set_system_admin("owner", false).is_err());
    assert!(control.set_user_enabled("owner", false).is_err());
    assert!(control.platform_set_user_enabled(&admin, "owner", false, 1, "freeze-last").is_err());

    control.platform_add_user(&admin, "other-owner", PASSWORD, "new-user")?;
    let other_tenant = Uuid::new_v4();
    control.platform_create_tenant(&admin, other_tenant, "知识库 B", "other-owner", "new-tenant")?;
    assert!(control.platform_set_user_enabled(&admin, "other-owner", false, 1, "freeze-owner").is_err());
    let other_token = control.sign_in("other-owner", PASSWORD)?;
    let other = control.session(&other_token)?;
    assert!(!other.is_system_admin);
    assert!(control.platform_tenants(&other).is_err());
    assert!(control.switch(&admin, &other_tenant.to_string(), admin.scope_version).is_err());

    let current = select(&control, &token, &tenant)?;
    control.platform_set_tenant_enabled(&current.session, &tenant, false, "pause")?;
    assert!(control.read_scoped(&current, |_, _| Ok(())).is_err());
    let after_pause = control.session(&token)?;
    assert!(after_pause.tenant_id.is_none());
    control.platform_set_tenant_enabled(&after_pause, &tenant, true, "resume")?;
    assert!(select(&control, &token, &tenant).is_ok());

    control.set_system_admin("other-owner", true)?;
    assert!(control.session(&other_token).is_err());
    control.set_system_admin("owner", false)?;
    assert!(control.session(&token).is_err());
    assert!(control.set_system_admin("other-owner", false).is_err());
    Ok(())
}

mod department_access;
mod handover;
