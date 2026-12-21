//! C3: the business connection never upgrades an existing database.
use anyhow::{ensure, Context, Result};
use rusqlite::Connection;

pub(super) const DDL: &str = include_str!("../control.sql");
pub(super) const VERSION: i64 = 2;

pub(super) fn check(db: &Connection) -> Result<()> {
    db.prepare("SELECT old_path,name,identity FROM enterprise_folder_rename_intents LIMIT 0")
        .context("请停服备份后执行 ./app.sh migrate 增加目录改名恢复表")?;
    // A version marker alone must not turn a v1 file into an openable v2 instance.
    db.prepare(
        "SELECT a.stage,a.source,s.was_active,s.previous_auto_sync,r.reason
        FROM audit_logs a,enterprise_job_suspensions s,enterprise_job_stop_reasons r LIMIT 0",
    )
    .context("企业控制库版本 2 结构不完整")?;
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
            let added = !tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='enterprise_folder_rename_intents'")?
                .exists([])?;
            if added {
                let start = DDL.find("CREATE TABLE IF NOT EXISTS enterprise_folder_rename_intents").unwrap();
                let end = DDL.find("CREATE TABLE IF NOT EXISTS enterprise_folder_action_intents").unwrap();
                tx.execute_batch(&DDL[start..end])?;
            }
            if !old_audit(&tx)? {
                validate(&tx)?;
                tx.commit()?;
                return Ok(added);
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
            validate(&tx)?;
            tx.commit()?;
            return Ok(true);
        }
        ensure!(version == 1, "企业控制库版本不兼容");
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
        tx.execute_batch(DDL)?;
        tx.execute_batch("INSERT INTO audit_logs(id,tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,stage,source)
            SELECT id,tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,'legacy',''
            FROM audit_logs_v1 ORDER BY id;
            DROP TABLE audit_logs_v1;")?;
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
        validate(&tx)?;
        tx.pragma_update(None, "user_version", VERSION)?;
        #[cfg(feature = "test-fault-injection")]
        if std::env::var("SAG_TEST_C3_EXIT_BEFORE_COMMIT").as_deref() == Ok("1") {
            std::process::exit(86)
        }
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(target_os = "linux")]
pub(in crate::enterprise) use linux::migrate;
