//! P2-7. Exercise the actual control transactions with temporary tenants.
use super::{select, setup, Control, Scope, PASSWORD};
use crate::enterprise::library::Library;
use anyhow::Result;
use rusqlite::params;
use uuid::Uuid;

fn join(c: &Control, owner: &str, t: &str, login: &str) -> Result<(String, String)> {
    c.add_user(login, PASSWORD)?;
    let id = c.invite(&select(c, owner, t)?, login, "invite")?;
    let tok = c.sign_in(login, PASSWORD)?;
    c.accept(&c.session(&tok)?, &id, "accept")?;
    Ok((tok, id))
}
fn sole_manager_folder(c: &Control, tenant: &str, member: &Scope, state: &str) -> Result<Uuid> {
    let f = Uuid::new_v4();
    c.write(|db|{
        db.execute("INSERT INTO folders(id,tenant_id,name,storage_name,state,created_by,permission_mode) VALUES(?,?,'records','records',?,?,'custom')",
          params![f.to_string(),tenant,state,member.session.user_id])?;
        db.execute("INSERT INTO folder_permissions(tenant_id,folder_id,principal,member_id,level) VALUES(?,?,'user',?,3)",
          params![tenant,f.to_string(),member.member_id])?;
        Ok(())
    })?;
    Ok(f)
}
fn direct_manager_count(c: &Control, f: Uuid) -> Result<i64> {
    c.read(|db|Ok(db.query_row("SELECT count(*) FROM folder_permissions p JOIN tenant_members m ON m.id=p.member_id JOIN users u ON u.id=m.user_id WHERE p.folder_id=? AND p.level=3 AND u.enabled=1 AND m.state='active'",[f.to_string()],|r|r.get(0))?))
}
fn errcode(err: anyhow::Error) -> String {
    err.downcast_ref::<crate::enterprise::control::Rejected>()
        .unwrap()
        .1
        .to_owned()
}

fn freeze_and_recover() -> Result<(String, i64, usize)> {
    let tmp = tempfile::tempdir()?;
    let (c, t) = setup(&tmp.path().join("root"))?;
    let a = c.sign_in("owner", PASSWORD)?;
    let (b, _) = join(&c, &a, &t, "incoming")?;
    c.add_user("operator", PASSWORD)?;
    c.set_system_admin("operator", true)?;
    let op = c.session(&c.sign_in("operator", PASSWORD)?)?;
    let other = Uuid::new_v4();
    c.create_tenant(other, "Another", "incoming")?;
    let active = select(&c, &a, &t)?;
    let f = sole_manager_folder(&c, &t, &active, "active")?;
    let job = Uuid::new_v4().to_string();
    c.write(|db|{
        db.execute("INSERT INTO enterprise_api_keys(id,tenant_id,member_id,user_id,name,digest,prefix,created_at) VALUES('test',?,?,?,'test','test','test',1)",params![t,active.member_id,active.session.user_id])?;
        db.execute("INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state) VALUES(?,?,?,?,?,'active')",params![job,t,active.member_id,active.session.user_id,f.to_string()])?;
        Ok(())
    })?;
    let state = || {
        c.read(|db|Ok(db.query_row("SELECT k.revoked_at IS NOT NULL,j.state,t.state,t.acl_version FROM enterprise_api_keys k JOIN enterprise_online_jobs j ON j.member_id=k.member_id JOIN tenants t ON t.id=k.tenant_id WHERE k.id='test'",[],|r|Ok((r.get::<_,bool>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?)))?))
    };
    let before = state()?;
    assert_eq!(
        (before.0, before.1.as_str(), before.2.as_str()),
        (false, "active", "active")
    );
    assert_eq!(
        errcode(
            c.platform_set_user_enabled(&op, "owner", false, 1, "web")
                .unwrap_err()
        ),
        "owner_required"
    );
    assert_eq!(state()?, before);
    assert!(c.session(&a).is_ok());
    assert_eq!(c.set_user_enabled("owner", false)?, vec![t.clone()]);
    assert!(c.set_user_enabled("owner", false)?.is_empty());
    assert!(c.session(&a).is_err());
    assert!(state()?.0);
    assert_eq!(state()?.1, "disabled");
    assert_eq!(state()?.2, "paused");
    let paused = c.platform_handover(&op, &active.session.user_id)?;
    assert_eq!(paused["enabled"], false);
    assert_eq!(paused["departments"][0]["state"], "paused");
    assert_eq!(paused["departments"][0]["sole_count"], 1);
    assert_eq!(select(&c, &b, &other.to_string())?.role, "owner");
    let preview = c.recovery_preview(t.parse()?)?;
    let version = preview["acl_version"].as_i64().unwrap();
    assert_eq!(preview["missing_managers"][0]["folder_id"], f.to_string());
    assert_eq!(
        errcode(
            c.recover_tenant(t.parse()?, version, "incoming", &[])
                .unwrap_err()
        ),
        "manager_required"
    );
    assert_eq!(state()?.2, "paused");
    assert_eq!(direct_manager_count(&c, f)?, 0);
    c.recover_tenant(
        t.parse()?,
        version,
        "incoming",
        &[(f, "incoming".to_owned())],
    )?;
    assert_eq!(select(&c, &b, &t)?.role, "owner");
    assert_eq!(direct_manager_count(&c, f)?, 1);
    c.set_user_enabled("owner", true)?;
    assert!(c.session(&a).is_err());
    assert!(state()?.0);
    assert_eq!(state()?.1, "disabled");
    let prior = select(&c, &c.sign_in("owner", PASSWORD)?, &t)?;
    let visible = Library::default().folders(&c, &prior)?;
    Ok((prior.role, direct_manager_count(&c, f)?, visible.len()))
}

#[test]
fn web_freeze_rolls_back_and_incomplete_takeover_leaves_department_paused() -> Result<()> {
    // The shared exercise checks every transition, including key and job state.
    freeze_and_recover()?;
    Ok(())
}

#[test]
fn unfreezing_must_not_restore_handed_over_rights() -> Result<()> {
    assert_eq!(freeze_and_recover()?, ("member".to_owned(), 1, 0));
    Ok(())
}

#[test]
fn pending_directory_manager_only() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (c, t) = setup(&tmp.path().join("root"))?;
    c.set_system_admin("owner", true)?;
    let a = c.sign_in("owner", PASSWORD)?;
    let (b, m) = join(&c, &a, &t, "manager")?;
    let f = sole_manager_folder(&c, &t, &select(&c, &b, &t)?, "pending")?;
    let actor = select(&c, &a, &t)?;
    let review = c.member_handover(&actor, &m)?;
    assert_eq!(review["pending_sole_count"], 1);
    assert_eq!(review["sole_count"], 1);
    assert_eq!(review["folders"], serde_json::json!([]));
    assert_eq!(
        errcode(
            c.platform_set_user_enabled(&actor.session, "manager", false, 1, "freeze")
                .unwrap_err()
        ),
        "manager_required"
    );
    assert_eq!(
        errcode(
            c.edit_member(&actor, &m, "remove", Some(actor.acl_version), "remove")
                .unwrap_err()
        ),
        "manager_required"
    );
    assert_eq!(direct_manager_count(&c, f)?, 1);
    assert!(c.session(&b).is_ok());
    assert_eq!(c.set_user_enabled("manager", false)?, vec![t.clone()]);
    let preview = c.recovery_preview(t.parse()?)?;
    assert_eq!(preview["owner"]["valid"], true);
    assert_eq!(
        preview["missing_managers"],
        serde_json::json!([{"folder_id":f,"state":"pending"}])
    );
    let version = preview["acl_version"].as_i64().unwrap();
    assert!(c.recover_tenant(t.parse()?, version, "owner", &[]).is_err());
    c.recover_tenant(t.parse()?, version, "owner", &[(f, "owner".into())])?;
    c.set_user_enabled("manager", true)?;
    assert_eq!(direct_manager_count(&c, f)?, 1);
    Ok(())
}

#[test]
fn concurrent_owner_transfers() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("root");
    let (c, t) = setup(&root)?;
    let a = c.sign_in("owner", PASSWORD)?;
    let (_, x) = join(&c, &a, &t, "one")?;
    let (_, y) = join(&c, &a, &t, "two")?;
    let second = Control::open(&root)?;
    let one = select(&c, &a, &t)?;
    let two = select(&second, &c.sign_in("owner", PASSWORD)?, &t)?;
    let wait = std::sync::Barrier::new(2);
    let writes = std::thread::scope(|set| {
        let left = set.spawn(|| {
            wait.wait();
            c.edit_member(&one, &x, "owner", Some(one.acl_version), "left")
        });
        let right = set.spawn(|| {
            wait.wait();
            second.edit_member(&two, &y, "owner", Some(two.acl_version), "right")
        });
        [left.join().unwrap(), right.join().unwrap()]
    });
    assert_eq!(writes.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        errcode(writes.into_iter().find_map(|r| r.err()).unwrap()),
        "scope_changed"
    );
    c.read(|db|{
        assert_eq!(db.query_row("SELECT count(*) FROM tenant_members WHERE tenant_id=? AND role='owner' AND state='active'",[&t],|r|r.get::<_,i64>(0))?,1);
        assert_eq!(db.query_row("SELECT count(*) FROM audit_logs WHERE tenant_id=? AND request_id IN ('left','right') AND result='ok'",[&t],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    })?;
    Ok(())
}

#[test]
fn review_counts_each_job_once_and_rejects_program_identities() -> Result<()> {
    use crate::enterprise::control::{digest, now, token};
    let tmp = tempfile::tempdir()?;
    let (control, tenant) = setup(&tmp.path().join("root"))?;
    control.set_system_admin("owner", true)?;
    let owner = select(&control, &control.sign_in("owner", PASSWORD)?, &tenant)?;
    let member = &owner.member_id;
    let user = &owner.session.user_id;
    let folder = sole_manager_folder(&control, &tenant, &owner, "active")?.to_string();
    let job = Uuid::new_v4().to_string();
    let key = format!("sag_{}", token());
    control.write(|db|{
        db.execute("INSERT INTO enterprise_online_jobs(id,tenant_id,member_id,user_id,folder_id,state)
                    VALUES(?1,?2,?3,?4,?5,'active'),('off',?2,?3,?4,?5,'disabled')",params![job,tenant,member,user,folder])?;
        db.execute("INSERT INTO enterprise_artifact_jobs(job_id,tenant_id,member_id,agent,source_folder_id,formats)
                    VALUES(?,?,?,'agent',?,'[]')",params![job,tenant,member,folder])?;
        db.execute("INSERT INTO enterprise_api_keys(id,tenant_id,member_id,user_id,name,digest,prefix,created_at,expires_at,revoked_at)
                    VALUES('ok',?1,?2,?3,'key-name',?4,'ok',1,NULL,NULL),
                          ('old',?1,?2,?3,'expired','old','old',1,?5,NULL),
                          ('off',?1,?2,?3,'revoked','off','off',1,NULL,?5)",params![tenant,member,user,digest(&key),now()])?;
        db.execute("INSERT INTO enterprise_api_key_folders VALUES('ok',?,?)",params![tenant,folder])?;
        Ok(())
    })?;
    let request = control.api_key_scope(&key, "test-read", "folders")?;
    let task = control.online_scope(&job)?;
    let changes = || control.read(|db| Ok(db.total_changes()));
    let before = changes()?;
    let platform = control.platform_handover(&owner.session, user)?;
    let local = control.member_handover(&owner, member)?;
    for row in [&platform["departments"][0], &local] {
        assert_eq!(row["live_keys"], 1);
        assert_eq!(row["active_jobs"], 1);
        assert_eq!(row["sole_count"], 1);
        assert!(!row.to_string().contains("key-name"));
    }
    assert!(!platform.to_string().contains(&folder));
    assert_eq!(local["folders"][0]["folder_id"], folder);
    for denied in [request, task] {
        assert!(control.platform_handover(&denied.session, user).is_err());
        assert!(control.member_handover(&denied, member).is_err());
        assert!(Library::default()
            .permission_snapshot(&control, &denied, &folder)
            .is_err());
    }
    assert_eq!(changes()?, before);
    Ok(())
}

#[test]
fn concurrent_role_change_cannot_mix_versions_in_one_review() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("root");
    let (reader, tenant) = setup(&root)?;
    let login = reader.sign_in("owner", PASSWORD)?;
    let (_, member) = join(&reader, &login, &tenant, "recipient")?;
    let owner = select(&reader, &login, &tenant)?;
    let writer = Control::open(&root)?;
    reader.read_browser_snapshot(&owner, |db, actor| {
        let state = || {
            db.query_row(
                "SELECT m.role,t.acl_version FROM tenant_members m
            JOIN tenants t ON t.id=m.tenant_id WHERE m.id=?",
                [&member],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
        };
        let before = state()?;
        assert_eq!(before, ("member".to_owned(), actor.acl_version));
        writer.edit_member(&owner, &member, "admin", Some(owner.acl_version), "concurrent-role")?;
        assert_eq!(state()?, before);
        Ok(())
    })?;
    assert_eq!(
        errcode(reader.member_handover(&owner, &member).unwrap_err()),
        "scope_changed"
    );
    let refreshed = select(&reader, &login, &tenant)?;
    let review = reader.member_handover(&refreshed, &member)?;
    assert_eq!(review["role"], "admin");
    assert_eq!(review["acl_version"], owner.acl_version + 1);
    Ok(())
}

#[test]
fn temporary_freeze_without_successor_keeps_original_access_and_requires_explicit_resume(
) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (c, t) = setup(&tmp.path().join("root"))?;
    let tenant = t.parse()?;
    c.add_user("operator", PASSWORD)?;
    c.set_system_admin("operator", true)?;
    let admin = c.session(&c.sign_in("operator", PASSWORD)?)?;
    let old = c.sign_in("owner", PASSWORD)?;
    let original = select(&c, &old, &t)?;
    let folder = sole_manager_folder(&c, &t, &original, "active")?;
    let invited = c.invite(&original, "operator", "pending")?;
    assert!(c.recovery_preview(tenant).is_err());
    assert_eq!(c.set_user_enabled("owner", false)?, vec![t.clone()]);
    let before = c.recovery_preview(tenant)?;
    assert_eq!(before["candidates"], serde_json::json!([]));
    let version = before["acl_version"].as_i64().unwrap();
    assert!(c
        .recover_tenant(tenant, version, "operator", &[(folder, "operator".into())])
        .is_err());
    assert!(c.accept(&admin, &invited, "cannot-accept").is_err());
    assert_eq!(before, c.recovery_preview(tenant)?);
    c.set_user_enabled("owner", true)?;
    let current = c.recovery_preview(tenant)?;
    assert_eq!(current["acl_version"], version + 1);
    assert_eq!(current["owner"]["valid"], true);
    assert_eq!(current["missing_managers"], serde_json::json!([]));
    assert!(c.recover_tenant(tenant, version + 1, "owner", &[]).is_err());
    assert!(c.session(&old).is_err());
    c.platform_set_tenant_enabled(&admin, &t, true, "explicit-resume")?;
    let actual = select(&c, &c.sign_in("owner", PASSWORD)?, &t)?;
    assert_eq!(actual.role, "owner");
    assert_eq!(actual.member_id, original.member_id);
    assert_eq!(direct_manager_count(&c, folder)?, 1);
    assert!(Library::default()
        .permission_snapshot(&c, &actual, &folder.to_string())
        .is_ok());
    Ok(())
}

#[test]
fn two_recovery_submissions_commit_exactly_one_owner_and_manager() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("root");
    let (c, t) = setup(&root)?;
    let tenant = t.parse()?;
    let old = c.sign_in("owner", PASSWORD)?;
    let (_, left) = join(&c, &old, &t, "left")?;
    let (_, right) = join(&c, &old, &t, "right")?;
    let folder = sole_manager_folder(&c, &t, &select(&c, &old, &t)?, "active")?;
    c.set_user_enabled("owner", false)?;
    let second = Control::open(&root)?;
    let preview = c.recovery_preview(tenant)?;
    let version = preview["acl_version"].as_i64().unwrap();
    let start = std::sync::Barrier::new(2);
    let results = std::thread::scope(|set| {
        let first = set.spawn(|| {
            start.wait();
            c.recover_tenant(tenant, version, "left", &[(folder, "left".into())])
        });
        start.wait();
        let other = second.recover_tenant(tenant, version, "right", &[(folder, "right".into())]);
        [first.join().unwrap(), other]
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let winner = if results[0].is_ok() { left } else { right };
    c.read(|db| {
        let (role,version_after,manager): (String,i64,String) = db.query_row(
            "SELECT m.role,t.acl_version,p.member_id FROM tenants t JOIN tenant_members m ON t.id=m.tenant_id
             JOIN folder_permissions p ON p.tenant_id=t.id WHERE m.id=? AND t.state='active' AND p.level=3",
            [&winner],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!((role.as_str(),version_after,manager), ("owner",version+1,winner));
        assert_eq!(db.query_row("SELECT count(*) FROM audit_logs WHERE action='tenant_recovered' AND result='ok'",
                                [],|r| r.get::<_,i64>(0))?,1);
        Ok(())
    })?;
    assert_eq!(direct_manager_count(&c, folder)?, 1);
    Ok(())
}
