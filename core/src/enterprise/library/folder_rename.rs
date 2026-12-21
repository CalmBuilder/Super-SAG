use super::*;
use crate::index_status::IndexLane;
use rusqlite::Transaction;

struct RenamePlan {
    path: PathBuf,
    root: String,
    identity: String,
}

impl Library {
    pub(crate) fn rename(
        &self, control: &Control, caller: &Scope, input: Rename, request: &str,
    ) -> Result<()> {
        let name = component(&input.name)?;
        control.read_scoped(caller, |db, scope| Tree::load(db, scope)?.permit(&input.folder_id, 3))?;
        let service = self.tenant_service(control, &caller.tenant_id)?;
        let _writing = service.writing_access.try_write()
            .map_err(|_| control::Rejected(409, "folder_busy", "请等待写作任务完成后再重命名"))?;
        let _conversation = service.conversation_access.try_write()
            .map_err(|_| control::Rejected(409, "folder_busy", "请等待问答完成后再重命名"))?;
        let _online = service.online_import.exclusive()
            .map_err(|_| control::Rejected(409, "folder_busy", "请等待导入完成后再重命名"))?;
        let _storage = service.store.folder_move_access()
            .ok_or_else(|| control::Rejected(409, "folder_busy", "请等待索引或文档转换完成后再重命名"))?;
        let operation = control::id();
        let base = service.data_dir.join("web-library");
        let result = control.write_upload(caller, &operation, |db, scope| {
            let tree = Tree::load(db, scope)?;
            tree.permit(&input.folder_id, 3)?;
            let folder = tree.folders.get(&input.folder_id).ok_or_else(control::missing)?;
            let path = tree.path(&base, &folder.id)?;
            if service.store.is_excluded(&path)? {
                return Err(control::missing());
            }
            let identity = deletion_directory_identity(&path)?;
            let occupied: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM folders WHERE tenant_id=? AND parent_id IS ? AND id<>?
                    AND state<>'deleted' AND (name=? OR storage_name=?))",
                params![scope.tenant_id, folder.parent_id, folder.id, name, name],
                |row| row.get(0),
            )?;
            if occupied {
                return Err(control::conflict());
            }
            if folder.storage_name == name {
                if folder.name != name {
                    finish(db, &scope.tenant_id, &scope.member_id, &folder.id, name, request)?;
                }
                return Ok((None, false));
            }
            let target = path.with_file_name(name);
            if !path_is_missing(&target)? || service.store.is_excluded(&target)? {
                return Err(control::conflict());
            }
            let root = service.store.roots()?.into_iter().find(|root| path.starts_with(&root.path))
                .ok_or_else(control::missing)?.path;
            if [IndexLane::Primary, IndexLane::Enhancement].iter().any(|lane|
                service.store.indexing.is_active(&root, *lane)) {
                return Err(control::Rejected(409, "folder_busy", "请等待索引完成后再重命名").into());
            }
            db.execute(
                "INSERT INTO enterprise_folder_rename_intents
                    (tenant_id,member_id,operation_id,folder_id,old_path,name,identity,request_id)
                 VALUES(?,?,?,?,?,?,?,?)",
                params![scope.tenant_id, scope.member_id, operation, folder.id, store::path_text(&path)?,
                    name, identity, request],
            )?;
            Ok((Some(RenamePlan { path, root, identity }), true))
        }, |db, scope, plan| {
            let plan = plan.as_ref().context("目录改名计划缺失")?;
            let target = plan.path.with_file_name(name);
            let mut tenant = service.store.connection();
            update_paths(&mut tenant, &plan.path, &target, name, || {
                ensure!(deletion_directory_identity(&plan.path)? == plan.identity, "原目录已变化");
                rename_on_disk(&plan.path, &target)?;
                super::test_file_publish_crash("folder_rename_after_move");
                ensure!(deletion_directory_identity(&target)? == plan.identity, "新目录与原目录不一致");
                fs::File::open(target.parent().context("缺少上级目录")?)?.sync_all()?;
                Ok(())
            })?;
            super::test_file_publish_crash("folder_rename_after_tenant_commit");
            finish(db, &scope.tenant_id, &scope.member_id, &input.folder_id, name, request)?;
            remove_intent(db, &scope.tenant_id, &operation)
        });
        match result {
            Ok((Some(plan), true)) => {
                let target = plan.path.with_file_name(name);
                if Path::new(&plan.root) == plan.path {
                    service.scan.send(IndexRequest::SyncWatches)?;
                    indexer::queue_scan(&service.store, &service.scan, store::path_text(&target)?)?;
                } else {
                    service.scan.send(IndexRequest::Paths { root: plan.root, paths: vec![target] })?;
                }
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(error) => {
                if discard_unmoved(control, &caller.tenant_id, &operation)? {
                    return Err(error);
                }
                eprintln!("企业目录改名等待恢复：{error:#}");
                Err(control::Rejected(503, "folder_rename_recovery_required",
                    "目录改名待恢复，请联系部署者重启企业服务").into())
            }
        }
    }
}

fn finish(
    db: &Transaction<'_>, tenant: &str, member: &str, folder: &str, name: &str, request: &str,
) -> Result<()> {
    ensure!(db.execute("UPDATE folders SET name=?1,storage_name=?1 WHERE tenant_id=?2 AND id=?3 AND state='active'",
        params![name, tenant, folder])? == 1, "待改名的目录不存在");
    control::bump_acl(db, tenant)?;
    control::audit(db, Some(tenant), Some(member), request, "folder_renamed", folder)
}

fn remove_intent(db: &Transaction<'_>, tenant: &str, operation: &str) -> Result<()> {
    ensure!(db.execute("DELETE FROM enterprise_folder_rename_intents WHERE tenant_id=? AND operation_id=?",
        params![tenant, operation])? == 1, "目录改名回执不存在");
    Ok(())
}

fn discard_unmoved(control: &Control, tenant: &str, operation: &str) -> Result<bool> {
    control.write(|db| {
        let intent = db.query_row(
            "SELECT old_path,identity FROM enterprise_folder_rename_intents WHERE tenant_id=? AND operation_id=?",
            params![tenant, operation],
            |row| Ok((PathBuf::from(row.get::<_, String>(0)?), row.get::<_, String>(1)?)),
        ).optional()?;
        match intent {
            None => Ok(true),
            Some((path, identity)) if deletion_directory_identity(&path).is_ok_and(|actual| actual == identity) => {
                remove_intent(db, tenant, operation)?;
                Ok(true)
            }
            Some(_) => Ok(false),
        }
    })
}

fn update_paths(
    conn: &mut Connection, old: &Path, target: &Path, name: &str, move_directory: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch("PRAGMA defer_foreign_keys=ON")?;
    let old_text = store::path_text(old)?;
    let new_text = store::path_text(target)?;
    let relocate = |path: &Path| path.strip_prefix(old).ok().map(|tail| {
        if tail.as_os_str().is_empty() { target.to_owned() } else { target.join(tail) }
    });
    tx.execute("UPDATE managed_files SET path=?2||substr(path,length(?1)+1)
        WHERE instr(path,?1||'/')=1", params![old_text, new_text])?;
    for column in ["original", "backup"] {
        tx.execute(&format!("UPDATE enterprise_artifact_deletions SET {column}=?2||substr({column},length(?1)+1)
            WHERE instr({column},?1||'/')=1"), params![old_text, new_text])?;
    }
    crate::data_directory::rewrite_references(&tx, Some(&old_text), relocate)?;
    tx.execute("UPDATE roots SET name=? WHERE path=?", params![name, new_text])?;
    // A nested folder name contributes to the result title.
    tx.execute("INSERT OR IGNORE INTO pending_search_refresh SELECT id FROM documents
        WHERE instr(path,?1||'/')=1", [&new_text])?;
    move_directory()?;
    tx.commit()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn rename_on_disk(old: &Path, new: &Path) -> Result<()> {
    use std::{ffi::CString, os::{fd::AsRawFd, unix::ffi::OsStrExt}};
    let parent = old.parent().context("缺少上级目录")?;
    ensure!(new.parent() == Some(parent), "目标目录不在同一父目录");
    checked_directory(parent)?;
    let directory = fs::File::open(parent)?;
    let before = CString::new(old.file_name().context("原目录名称无效")?.as_bytes())?;
    let after = CString::new(new.file_name().context("目标目录名称无效")?.as_bytes())?;
    // The two names are single path components relative to the opened directory.
    let status = unsafe { libc::renameat2(directory.as_raw_fd(), before.as_ptr(),
        directory.as_raw_fd(), after.as_ptr(), libc::RENAME_NOREPLACE) };
    if status != 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::AlreadyExists {
            return Err(control::conflict());
        }
        return Err(error).context("无法重命名服务器目录");
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn rename_on_disk(_: &Path, _: &Path) -> Result<()> {
    anyhow::bail!("企业服务器目录改名需要 Linux")
}

pub(super) fn recover(control: &Control, tenant_filter: Option<&str>) -> Result<()> {
    control.write(|db| {
        let mut query = db.prepare(
            "SELECT tenant_id,member_id,operation_id,folder_id,old_path,name,identity,request_id
             FROM enterprise_folder_rename_intents WHERE (?1 IS NULL OR tenant_id=?1) ORDER BY tenant_id,operation_id",
        )?;
        let intents = query.query_map([tenant_filter], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
                row.get::<_, String>(3)?, PathBuf::from(row.get::<_, String>(4)?),
                row.get::<_, String>(5)?, row.get::<_, String>(6)?, row.get::<_, String>(7)?))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        for (tenant, member, operation, folder, path, name, identity, request) in intents {
            for id in [&tenant, &member, &operation, &folder] { Uuid::parse_str(id)?; }
            let data = mode::tenant_path(&control.data, &tenant)?;
            mode::validate_tenant(&data, &tenant)?;
            let base = data.join("web-library");
            ensure!(path.starts_with(&base) && path != base, "待恢复目录不属于当前租户");
            checked_directory(path.parent().context("缺少上级目录")?)?;
            if path_is_missing(&path)? {
                let name = component(&name)?;
                let target = path.with_file_name(name);
                ensure!(deletion_directory_identity(&target)? == identity, "待恢复的新目录身份不符");
                let mut conn = Connection::open_with_flags(data.join("sag.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
                conn.busy_timeout(std::time::Duration::from_secs(5))?;
                conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
                update_paths(&mut conn, &path, &target, name, || Ok(()))?;
                finish(db, &tenant, &member, &folder, name, &request)?;
            } else {
                ensure!(deletion_directory_identity(&path)? == identity, "待恢复的原目录身份不符");
            }
            remove_intent(db, &tenant, &operation)?;
        }
        Ok(())
    })
}
