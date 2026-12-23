//! P2-1 compatibility tests. Exercise the existing department and folder rules
//! without requiring an organization, a network listener or a live deployment.
use super::{select, setup, PASSWORD};
use crate::enterprise::{
    control::Rejected,
    library::{FolderCreation, Library},
};
use anyhow::Result;
use serde_json::json;
use std::sync::Barrier;
use uuid::Uuid;

#[test]
fn accepting_and_removing_the_same_invitation_cannot_revive_a_retired_member() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (control, tenant) = setup(&temp.path().join("enterprise"))?;
    control.add_user("staff", PASSWORD)?;
    let owner = control.sign_in("owner", PASSWORD)?;
    let token = control.sign_in("staff", PASSWORD)?;
    let session = control.session(&token)?;
    let manager = select(&control, &owner, &tenant)?;
    let member = control.invite(&manager, "staff", "invite")?;
    assert_eq!(control.invite(&manager, "staff", "again")?, member);

    // Both callers have already loaded their state. Whichever commits first
    // determines the exact error the second caller must see.
    let start = Barrier::new(2);
    let (accept, remove) = std::thread::scope(|scope| {
        let accepting = scope.spawn(|| {
            start.wait();
            control.accept(&session, &member, "accept")
        });
        start.wait();
        let remove = control.edit_member(&manager, &member, "remove", Some(manager.acl_version), "cancel");
        (accepting.join().unwrap(), remove)
    });
    match (accept, remove) {
        (Err(e), Ok(())) => assert_eq!(e.downcast_ref::<Rejected>().unwrap().1, "not_found"),
        (Ok(()), Err(e)) => {
            assert_eq!(e.downcast_ref::<Rejected>().unwrap().1, "scope_changed");
            assert_eq!(select(&control, &token, &tenant)?.member_id, member);
            let fresh = select(&control, &owner, &tenant)?;
            control.edit_member(&fresh, &member, "remove", Some(fresh.acl_version), "remove-after-refresh")?;
        }
        outcome => panic!("unexpected invitation race: {outcome:?}"),
    }
    let err = control
        .accept(&control.session(&token)?, &member, "late-accept")
        .unwrap_err();
    assert_eq!(err.downcast_ref::<Rejected>().unwrap().1, "not_found");
    assert!(select(&control, &token, &tenant).is_err());
    let fresh = select(&control, &owner, &tenant)?;
    let next = control.invite(&fresh, "staff", "reinvite")?;
    assert_ne!(next, member);
    assert!(select(&control, &token, &tenant).is_err());
    control.accept(&control.session(&token)?, &next, "accept-new")?;
    control.accept(&control.session(&token)?, &next, "repeat-accept")?;
    assert_eq!(select(&control, &token, &tenant)?.member_id, next);
    Ok(())
}

#[test]
fn department_admin_and_tenant_all_cannot_cross_a_custom_folder_boundary() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (control, finance) = setup(&temp.path().join("enterprise"))?;
    let tech = Uuid::new_v4();
    control.create_tenant(tech, "技术部", "owner")?;
    let tech = tech.to_string();
    control.add_user("staff", PASSWORD)?;
    let owner = control.sign_in("owner", PASSWORD)?;
    let staff = control.sign_in("staff", PASSWORD)?;
    let library = Library::default();
    let create = |tenant: &str, name: &str, parent_id| {
        let scope = select(&control, &owner, tenant)?;
        library.create(
            &control,
            &scope,
            FolderCreation {
                operation_id: Uuid::new_v4(),
                name: name.to_owned(),
                parent_id,
                manager_id: None,
            },
            "create",
        )
    };
    let invite = |tenant: &str| -> Result<String> {
        let member = control.invite(&select(&control, &owner, tenant)?, "staff", "invite")?;
        control.accept(&control.session(&staff)?, &member, "accept")?;
        Ok(member)
    };
    let finance_member = invite(&finance)?;
    let tech_member = invite(&tech)?;
    assert_ne!(finance_member, tech_member);
    let actor = select(&control, &owner, &finance)?;
    control.edit_member(
        &actor,
        &finance_member,
        "admin",
        Some(actor.acl_version),
        "promote",
    )?;

    let root = create(&finance, "报销", None)?;
    let guide = create(&finance, "指南", Some(root.clone()))?;
    let private = create(&finance, "凭证", Some(root.clone()))?;
    create(&tech, "报销", None)?;
    let manager = select(&control, &owner, &finance)?.member_id;
    let assign = |folder: &str, grants| {
        let scope = select(&control, &owner, &finance)?;
        library.permissions(
            &control,
            &scope,
            serde_json::from_value(json!({
                "folder_id": folder, "custom": true, "grants": grants, "acl_version": scope.acl_version
            }))?,
            "permissions",
        )
    };
    let keep_manager = json!({"member_id":manager,"level":3});
    assign(
        &root,
        json!([keep_manager, {"member_id":null,"level":1},
        {"member_id":finance_member,"level":2}]),
    )?;
    assign(&private, json!([keep_manager]))?;
    let visible = |tenant: &str| -> Result<_> {
        let scope = select(&control, &staff, tenant)?;
        Ok(library
            .folders(&control, &scope)?
            .into_iter()
            .map(|row| (row.id, row.level))
            .collect::<std::collections::BTreeMap<_, _>>())
    };
    let expected = std::collections::BTreeMap::from([(root.clone(), 2), (guide.clone(), 2)]);
    assert_eq!(visible(&finance)?, expected);
    assert!(visible(&tech)?.is_empty());
    // A member ID from the same user's other department must fail atomically.
    let err = assign(
        &private,
        json!([keep_manager, {"member_id":tech_member,"level":1}]),
    )
    .unwrap_err();
    assert_eq!(err.downcast_ref::<Rejected>().unwrap().1, "not_found");
    assert_eq!(visible(&finance)?, expected);

    let actor = select(&control, &owner, &finance)?;
    control.edit_member(
        &actor,
        &finance_member,
        "remove",
        Some(actor.acl_version),
        "retire",
    )?;
    assert_ne!(invite(&finance)?, finance_member);
    // The new member only inherits the department-wide read grant.
    assert_eq!(
        visible(&finance)?,
        std::collections::BTreeMap::from([(root, 1), (guide, 1)])
    );
    assert!(visible(&tech)?.is_empty());
    Ok(())
}
