//! C3: the business connection never upgrades an existing database.
use anyhow::{ensure, Context, Result};
use rusqlite::Connection;

pub(super) const DDL: &str = include_str!("../control.sql");
pub(super) const VERSION: i64 = 6;

// Share the constraint and default between new installations and offline upgrades.
fn download_column() -> &'static str {
    DDL.lines()
        .map(str::trim)
        .find(|line| line.starts_with("restrict_original_downloads "))
        .expect("download policy column in control.sql")
        .trim_end_matches(',')
}

fn organization_ddl() -> &'static str {
    &DDL[DDL
        .find("CREATE TABLE IF NOT EXISTS organizations (")
        .unwrap()..]
}

fn share_ddl() -> &'static str {
    &DDL[DDL.find("CREATE TABLE IF NOT EXISTS folder_shares (").unwrap()..]
}

fn check_organizations(db: &Connection, ddl: &str) -> Result<()> {
    // Match the constraints and partial unique index as well as the columns.
    for sql in ddl
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let name = sql
            .split("IF NOT EXISTS ")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        let expected = sql.replace(" IF NOT EXISTS", "");
        ensure!(
            db.prepare("SELECT 1 FROM sqlite_schema WHERE name=? AND sql=?")?
                .exists([name, expected.as_str()])?,
            "控制库组织结构不完整：{name}"
        );
    }
    ensure!(
        !db.prepare(
            "SELECT 1 FROM organizations o WHERE NOT EXISTS (
         SELECT 1 FROM organization_tenant_members m WHERE m.organization_id=o.id
         AND m.tenant_id=o.owner_tenant_id AND m.role='admin')"
        )?
        .exists([])?,
        "公司牵头部门缺失或角色异常"
    );
    ensure!(
        !db.prepare(
            "SELECT 1 FROM organization_join_requests r
            JOIN organization_tenant_members m USING(organization_id,tenant_id)
            WHERE r.status='pending' LIMIT 1"
        )?
        .exists([])?,
        "已加入组织的部门仍有待审申请"
    );
    Ok(())
}

pub(super) fn check(db: &Connection) -> Result<()> {
    check_organizations(db, organization_ddl())?;
    ensure!(
        !db.prepare("SELECT 1 FROM folder_shares s WHERE s.state!='revoked' AND (
            NOT EXISTS (SELECT 1 FROM organization_tenant_members m WHERE m.id=s.source_membership_id
                AND m.tenant_id=s.source_tenant_id AND m.organization_id=s.organization_id
                AND m.role IN ('editor','admin')) OR
            NOT EXISTS (SELECT 1 FROM folders f WHERE f.id=s.folder_id AND f.tenant_id=s.source_tenant_id
                AND f.state='active') OR
            (s.state='active' AND NOT EXISTS (SELECT 1 FROM folder_share_scope r
                WHERE r.share_id=s.id AND r.folder_id=s.folder_id))) LIMIT 1")?.exists([])?,
        "共享的来源关系或目录范围无效"
    );
    // A stored scope must be a subset of the currently inheriting branch.
    ensure!(
        !db.prepare("WITH RECURSIVE approved(share_id, tenant_id, folder_id) AS (
                SELECT id, source_tenant_id, folder_id FROM folder_shares WHERE state='active'
                UNION
                SELECT a.share_id, a.tenant_id, f.id FROM approved a
                JOIN folders f ON f.tenant_id=a.tenant_id AND f.parent_id=a.folder_id
                JOIN folder_share_scope r ON r.share_id=a.share_id AND r.folder_id=f.id
                WHERE f.state='active' AND f.permission_mode='inherit'
            ) SELECT 1 FROM folder_share_scope r WHERE NOT EXISTS (
                SELECT 1 FROM approved a WHERE a.share_id=r.share_id
                AND a.tenant_id=r.source_tenant_id AND a.folder_id=r.folder_id) LIMIT 1")?.exists([])?,
        "共享含未确认或不再继承的目录"
    );
    let tenants: String = db.query_row(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name='tenants'",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        tenants.contains(download_column())
            && !db.prepare("SELECT 1 FROM tenants WHERE restrict_original_downloads IS NULL
                OR restrict_original_downloads NOT IN (0,1) LIMIT 1")?.exists([])?,
        "控制库原件下载策略缺失或无效"
    );
    db.prepare("SELECT old_path,name,identity FROM enterprise_folder_rename_intents LIMIT 0")
        .context("请停服备份后执行 ./app.sh migrate 增加目录改名恢复表")?;
    // A version marker alone does not prove the earlier migrations ran.
    db.prepare(
        "SELECT a.stage,a.source,s.was_active,s.previous_auto_sync,r.reason
        FROM audit_logs a,enterprise_job_suspensions s,enterprise_job_stop_reasons r LIMIT 0",
    )
    .context("企业控制库版本 6 结构不完整")?;
    let generation: i64 = db.query_row(
        "SELECT generation FROM audit_retention WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    ensure!(generation >= 0, "审计清理代无效");
    ensure!(
        !old_audit(db)?,
        "请停服备份后执行 ./app.sh migrate 更新审计表"
    );
    Ok(())
}

fn old_audit(db: &Connection) -> Result<bool> {
    let sql: String = db.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='audit_logs'",
        [],
        |r| r.get(0),
    )?;
    let table = audit_ddl()
        .split(';')
        .next()
        .unwrap()
        .replace(" IF NOT EXISTS", "");
    if sql == table {
        return Ok(false);
    }
    ensure!(sql == table.replace(",'aborted'", ""), "未知审计表结构");
    Ok(true)
}

fn audit_ddl() -> &'static str {
    &DDL[DDL.find("CREATE TABLE IF NOT EXISTS audit_logs").unwrap()
        ..DDL
            .find("CREATE TABLE IF NOT EXISTS enterprise_file_intents")
            .unwrap()]
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use rusqlite::{params, OptionalExtension, TransactionBehavior};
    use std::collections::BTreeMap;

    fn validate(db: &Connection) -> Result<()> {
        check(db)?;
        ensure!(
            db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? == "ok"
                && !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
            "控制库完整性检查失败"
        );
        ensure!(
            db.prepare(
                "SELECT 1 FROM bootstrap b JOIN tenants t ON b.tenant_id=t.id
            JOIN users u ON b.owner_user_id=u.id WHERE b.id=1 AND t.state!='provisioning'"
            )?
            .exists([])?,
            "旧实例未完成初始化"
        );
        // Compare every required table, column and index with a clean installation.
        let reference = Connection::open_in_memory()?;
        reference.execute_batch(DDL)?;
        let mut objects = reference
            .prepare("SELECT type,name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'")?;
        let mut rows = objects.query([])?;
        while let Some(row) = rows.next()? {
            let kind: String = row.get(0)?;
            let name: String = row.get(1)?;
            ensure!(
                db.prepare("SELECT 1 FROM sqlite_schema WHERE type=? AND name=?")?
                    .exists(params![kind, name])?,
                "控制库缺少 {name}"
            );
            if kind == "table" {
                let columns = |conn: &Connection| -> Result<BTreeMap<String, (String, i64, i64, Option<String>)>> {
                    let mut stmt =
                        conn.prepare("SELECT name,type,[notnull],pk,dflt_value FROM pragma_table_info(?)")?;
                    let rows = stmt.query_map([&name], |r| {
                        Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                    })?;
                    Ok(rows.collect::<rusqlite::Result<_>>()?)
                };
                ensure!(
                    columns(db)? == columns(&reference)?,
                    "控制库字段不匹配：{name}"
                );
            }
        }
        Ok(())
    }

    pub(in crate::enterprise) fn migrate(
        db: &mut Connection,
        restored: impl FnOnce(&str, &str) -> Result<BTreeMap<String, Option<bool>>>,
    ) -> Result<bool> {
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;",
        )?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == VERSION {
            validate(&tx)?;
            tx.commit()?;
            return Ok(false);
        }
        ensure!(matches!(version, 1..=5), "企业控制库版本不兼容");
        if version == 5 {
            // v5 recorded read-only approvals. No earlier record grants model access.
            let old = organization_ddl().replace("model_policy TEXT NOT NULL DEFAULT '[]'", "model_allowed INTEGER NOT NULL DEFAULT 0 CHECK(model_allowed=0)");
            check_organizations(&tx, &old)?;
            ensure!(!tx.prepare("PRAGMA foreign_key_check")?.exists([])?, "旧共享引用无效");
            tx.execute_batch("DROP INDEX folder_share_current;
                DROP INDEX folder_share_by_folder;
                ALTER TABLE folder_share_operations RENAME TO prior_operations;
                ALTER TABLE folder_share_scope RENAME TO prior_scope;
                ALTER TABLE folder_shares RENAME TO prior_shares;")?;
        } else {
            ensure!(!tx.prepare(
                "SELECT 1 FROM sqlite_schema WHERE name='folder_shares' OR name GLOB 'folder_share_*'"
            )?.exists([])?, "旧库含未知共享记录");
        }
        if version < 3 {
            ensure!(!tx.prepare(
                "SELECT 1 FROM sqlite_schema WHERE name='organizations' OR name GLOB 'organization_*'"
            )?.exists([])?, "旧库含未知组织数据，拒绝自动接管");
            if version == 1 {
                upgrade_v1(&tx, restored)?;
            } else {
                repair_v2(&tx)?;
            }
            tx.execute_batch(organization_ddl().strip_suffix(share_ddl()).unwrap())?;
        }
        for kind in [
            "file",
            "conversion",
            "folder",
            "action",
            "maintenance",
            "folder_delete",
            "folder_rename",
            "folder_action",
            "cli_registration",
        ] {
            ensure!(
                !tx.prepare(&format!("SELECT 1 FROM enterprise_{kind}_intents LIMIT 1"))?
                    .exists([])?,
                "存在未完成的文件操作，请用匹配旧版处理后重新备份"
            );
        }
        // Never recreate missing v3 organization tables or adopt an unknown policy.
        if version < 4 {
            tx.execute_batch(&format!("ALTER TABLE tenants ADD COLUMN {}", download_column()))?;
        }
        tx.execute_batch(share_ddl())?;
        if version == 5 {
            tx.execute_batch("INSERT INTO folder_shares(id,organization_id,source_tenant_id,source_membership_id,
                folder_id,requested_by,confirmed_by,state,version,permission,created_at,updated_at)
                SELECT id,organization_id,source_tenant_id,source_membership_id,
                folder_id,requested_by,confirmed_by,state,version,permission,created_at,updated_at FROM prior_shares;
                INSERT INTO folder_share_scope SELECT * FROM prior_scope;
                INSERT INTO folder_share_operations SELECT * FROM prior_operations;
                DROP TABLE prior_operations;
                DROP TABLE prior_scope;
                DROP TABLE prior_shares;")?;
        }
        validate(&tx)?;
        tx.pragma_update(None, "user_version", VERSION)?;
        #[cfg(feature = "test-fault-injection")]
        if std::env::var("SAG_TEST_C3_EXIT_BEFORE_COMMIT").as_deref() == Ok("1") {
            std::process::exit(86)
        }
        tx.commit()?;
        Ok(true)
    }

    fn repair_v2(tx: &Connection) -> Result<()> {
        let added = !tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='enterprise_folder_rename_intents'")?
            .exists([])?;
        if added {
            let start = DDL
                .find("CREATE TABLE IF NOT EXISTS enterprise_folder_rename_intents")
                .unwrap();
            let end = DDL
                .find("CREATE TABLE IF NOT EXISTS enterprise_folder_action_intents")
                .unwrap();
            tx.execute_batch(&DDL[start..end])?;
        }
        if !old_audit(tx)? {
            return Ok(());
        }
        let mut count = 0;
        {
            let mut objects=tx.prepare("SELECT sql FROM sqlite_schema WHERE tbl_name='audit_logs' AND type IN ('index','trigger')")?;
            for definition in objects.query_map([], |r| r.get::<_, String>(0))? {
                let definition = definition?;
                ensure!(
                    audit_ddl()
                        .split(';')
                        .skip(1)
                        .any(|sql| sql.trim().replace(" IF NOT EXISTS", "") == definition),
                    "未知审计索引或触发器"
                );
                count += 1;
            }
        }
        ensure!(count == 4, "缺少审计索引");
        let high: i64 = tx.query_row(
            "SELECT coalesce(max(seq),0) FROM sqlite_sequence WHERE name='audit_logs'",
            [],
            |r| r.get(0),
        )?;
        tx.execute_batch(
            "DROP INDEX audit_tenant_page; DROP INDEX audit_cleanup;
            DROP INDEX audit_actor_page; DROP INDEX audit_action_page;
            ALTER TABLE audit_logs RENAME TO audit_logs_old;",
        )?;
        tx.execute_batch(audit_ddl())?;
        tx.execute_batch(
            "INSERT INTO audit_logs SELECT * FROM audit_logs_old ORDER BY id;
            DROP TABLE audit_logs_old;",
        )?;
        tx.execute(
            "UPDATE sqlite_sequence SET seq=max(seq,?) WHERE name='audit_logs'",
            [high],
        )?;
        Ok(())
    }

    fn upgrade_v1(
        tx: &Connection,
        restored: impl FnOnce(&str, &str) -> Result<BTreeMap<String, Option<bool>>>,
    ) -> Result<()> {
        for name in [
            "users",
            "tenants",
            "tenant_members",
            "bootstrap",
            "sessions",
            "folders",
            "folder_permissions",
            "audit_logs",
        ] {
            ensure!(
                tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?")?
                    .exists([name])?,
                "旧控制库缺少必要表：{name}"
            );
        }
        // Only the three known v1 additions may be absent. DDL fills optional tables.
        for (table, column, definition) in [
            (
                "users",
                "is_system_admin",
                "INTEGER NOT NULL DEFAULT 0 CHECK(is_system_admin IN (0,1))",
            ),
            (
                "enterprise_online_jobs",
                "requires_lan",
                "INTEGER NOT NULL DEFAULT 0 CHECK(requires_lan IN (0,1))",
            ),
        ] {
            if tx
                .prepare("SELECT 1 FROM sqlite_schema WHERE name=? AND type='table'")?
                .exists([table])?
                && !tx
                    .prepare("SELECT 1 FROM pragma_table_info(?) WHERE name=?")?
                    .exists([table, column])?
            {
                tx.execute_batch(&format!(
                    "ALTER TABLE {table} ADD COLUMN {column} {definition}"
                ))?;
            }
        }
        // An older repair added new_sha256 with an empty default. Recreate only
        // an empty intent table so both paths use the exact canonical definition.
        if tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='enterprise_conversion_intents'")?.exists([])?
            && !tx.prepare("SELECT 1 FROM pragma_table_info('enterprise_conversion_intents')
                WHERE name='new_sha256' AND dflt_value IS NULL")?.exists([])? {
            ensure!(!tx.prepare("SELECT 1 FROM enterprise_conversion_intents LIMIT 1")?.exists([])?,
                "存在未完成的转换，请先用匹配旧版处理");
            tx.execute_batch("DROP TABLE enterprise_conversion_intents")?;
        }
        ensure!(
            tx.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('audit_logs')",
                [],
                |r| r.get::<_, i64>(0)
            )? == 9,
            "旧库审计表字段不匹配，拒绝覆盖"
        );
        ensure!(!tx.prepare("SELECT 1 FROM sqlite_schema WHERE tbl_name='audit_logs' AND type IN ('trigger','index')")?.exists([])?,
            "旧库审计表含未知索引或触发器，拒绝覆盖");
        tx.execute_batch("ALTER TABLE audit_logs RENAME TO audit_logs_v1")?;
        tx.execute_batch(&DDL[..DDL.len() - organization_ddl().len()])?;
        tx.execute_batch("INSERT INTO audit_logs(id,tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,stage,source)
            SELECT id,tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,'legacy',''
            FROM audit_logs_v1 ORDER BY id;
            DROP TABLE audit_logs_v1;")?;
        let last:Option<(String,String)>=tx.query_row("SELECT request_id,resource_id FROM audit_logs
            WHERE action='restore_release' AND actor_type='deployment' AND result='ok' ORDER BY id DESC LIMIT 1",
            [],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let jobs = match last {
            Some((operation, hash)) => restored(&operation, &hash)?,
            None => BTreeMap::new(),
        };
        tx.execute_batch("INSERT INTO enterprise_job_suspensions(job_id,was_active,previous_auto_sync)
            SELECT j.id,0,a.auto_sync FROM enterprise_online_jobs j LEFT JOIN enterprise_artifact_jobs a ON a.job_id=j.id
            WHERE j.state='disabled';")?;
        for (job, auto) in jobs {
            tx.execute("UPDATE enterprise_job_suspensions SET was_active=1,previous_auto_sync=? WHERE job_id=?",
                params![auto,job])?;
        }
        tx.execute_batch("INSERT INTO enterprise_job_stop_reasons(job_id,reason)
            SELECT job_id,CASE was_active WHEN 1 THEN 'restore' ELSE 'manual' END FROM enterprise_job_suspensions;")?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(in crate::enterprise) use linux::migrate;
