//! Linux enterprise maintenance. The sibling directory itself is the stable flock
//! inode. Replacing state.json or the whole data tree cannot release the lock.
use super::mode;
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const IDENTITY: &str = ".maintenance-id";
const STATE: &str = "state.json";
const PENDING: &str = "initializing.json";
const ADOPTING: &str = "adopting.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    data_dir: PathBuf,
    instance_id: String,
    operation_id: String,
    phase: String,
    source_sha256: serde_json::Value,
    staging_dir: serde_json::Value,
}

fn present(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn private(path: &Path, directory: bool) -> Result<File> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | if directory { libc::O_DIRECTORY } else { 0 };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
        "维护文件权限或所有者不符"
    );
    ensure!(
        directory || (meta.is_file() && meta.nlink() == 1),
        "维护记录不是独立普通文件"
    );
    Ok(file)
}

fn read_record(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    private(path, false)?.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "维护记录过大");
    Ok(bytes)
}

fn publish(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(dir.join(name))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

pub struct Maintenance {
    _lock: File,
    root: PathBuf,
    dir: PathBuf,
}

impl Maintenance {
    fn acquire(path: &Path, exclusive: bool) -> Result<Self> {
        let absolute = std::path::absolute(path)?;
        let parent = absolute.parent().context("企业目录不可为根目录")?;
        if exclusive {
            mode::create_directory(parent)?;
        }
        let parent = parent.canonicalize()?;
        let name = absolute
            .file_name()
            .and_then(|n| n.to_str())
            .context("企业目录名无效")?;
        let root = parent.join(name);
        let dir = parent.join(format!(".{name}.maintenance"));
        if exclusive {
            match fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => File::open(&parent)?.sync_all()?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
        }
        let lock = private(&dir, true).context("维护目录缺失或不可用，请运行 ./app.sh diagnose")?;
        if exclusive {
            lock.try_lock()
        } else {
            lock.try_lock_shared()
        }
        .context("企业实例正在使用或维护中，请稍后重试")?;
        if present(&root)? {
            ensure!(root.symlink_metadata()?.is_dir(), "企业实例目录不能是链接");
        }
        Ok(Self {
            _lock: lock,
            root,
            dir,
        })
    }

    fn read_ready(&self, name: &str) -> Result<Record> {
        let r: Record = serde_json::from_slice(&read_record(&self.dir.join(name))?)
            .map_err(|_| anyhow::anyhow!("维护记录损坏"))?;
        ensure!(
            r.version == 1 && r.data_dir.as_os_str() == self.root.as_os_str(),
            "维护记录路径或版本不符"
        );
        for value in [&r.instance_id, &r.operation_id] {
            let id = Uuid::parse_str(value).context("维护标识无效")?;
            ensure!(!id.is_nil() && id.to_string() == *value, "维护标识无效");
        }
        ensure!(
            r.phase == "ready" && r.source_sha256.is_null() && r.staging_dir.is_null(),
            "企业实例尚未放行，请运行 ./app.sh diagnose"
        );
        Ok(r)
    }

    fn check_ready(&self) -> Result<()> {
        let r = self
            .read_ready(STATE)
            .context("请核对维护状态，禁止删除记录强行放行")?;
        ensure!(
            read_record(&self.root.join(IDENTITY))? == r.instance_id.as_bytes(),
            "企业实例身份与维护记录不符"
        );
        Ok(())
    }

    pub fn shared(root: &Path) -> Result<Self> {
        let guard = Self::acquire(root, false)?;
        guard.check_ready()?;
        Ok(guard)
    }

    fn record(&self) -> Record {
        Record {
            version: 1,
            data_dir: self.root.clone(),
            instance_id: Uuid::new_v4().to_string(),
            operation_id: Uuid::new_v4().to_string(),
            phase: "ready".into(),
            source_sha256: serde_json::Value::Null,
            staging_dir: serde_json::Value::Null,
        }
    }

    pub(super) fn initialize(root: &Path) -> Result<Self> {
        let guard = Self::acquire(root, true)?;
        ensure!(!present(&guard.dir.join(ADOPTING))?, "请先完成旧实例接管");
        if present(&guard.dir.join(STATE))? {
            guard.check_ready()?;
            ensure!(
                guard
                    .root
                    .join("control.sqlite")
                    .symlink_metadata()?
                    .is_file(),
                "企业控制库缺失"
            );
        } else if present(&guard.dir.join(PENDING))? {
            let pending = guard.read_ready(PENDING)?;
            if present(&guard.root.join(IDENTITY))? {
                ensure!(
                    read_record(&guard.root.join(IDENTITY))? == pending.instance_id.as_bytes(),
                    "初始化实例不匹配"
                );
            }
        } else {
            ensure!(
                !present(&guard.root)? || fs::read_dir(&guard.root)?.next().is_none(),
                "旧实例不能重新初始化，请停服核验后执行 maintenance-adopt"
            );
            publish(&guard.dir, PENDING, &serde_json::to_vec(&guard.record())?)?;
        }
        Ok(guard)
    }

    pub(super) fn finish(&self) -> Result<()> {
        if present(&self.dir.join(STATE))? {
            return self.check_ready();
        }
        self.commit(PENDING)
    }

    fn commit(&self, pending: &str) -> Result<()> {
        let r = self.read_ready(pending)?;
        if !present(&self.root.join(IDENTITY))? {
            publish(&self.root, IDENTITY, r.instance_id.as_bytes())?;
        }
        ensure!(
            read_record(&self.root.join(IDENTITY))? == r.instance_id.as_bytes(),
            "初始化身份不匹配"
        );
        fs::rename(self.dir.join(pending), self.dir.join(STATE))?;
        self._lock.sync_all()?;
        Ok(())
    }

    pub(super) fn offline(root: &Path) -> Result<Self> {
        let guard = Self::acquire(root, true)?;
        guard.check_ready()?;
        Ok(guard)
    }

    pub fn migrate(root: &Path) -> Result<bool> {
        use sha2::{Digest, Sha256};
        let guard = Self::acquire(root, true)?;
        guard.check_ready()?;
        let ready = guard.read_ready(STATE)?;
        let data = mode::enterprise_root(&guard.root)?;
        let path = data.join("control.sqlite");
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && meta.nlink() == 1,
            "控制库须为独立普通文件"
        );
        let _instance = crate::cli_service::lock_instance(&data)?;
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        super::control::schema::migrate(&mut db, |operation, hash| {
            ensure!(
                Uuid::parse_str(operation)?.to_string() == operation,
                "复核操作 ID 不符"
            );
            let mut bytes = Vec::new();
            private(&guard.dir.join(format!("review-{operation}.json")), false)?
                .take(64 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 64 * 1024 * 1024, "复核记录过大");
            let mut plan: serde_json::Value = serde_json::from_slice(&bytes)?;
            plan.sort_all_objects();
            ensure!(
                format!("{:x}", Sha256::digest(serde_json::to_vec(&plan)?)) == hash
                    && plan["record"]["instance_id"] == ready.instance_id
                    && plan["record"]["operation_id"] == operation
                    && plan["reason"] == "restore",
                "外部复核记录与控制库不匹配"
            );
            let mut jobs = std::collections::BTreeMap::new();
            for id in plan["disabled_jobs"]
                .as_array()
                .context("缺少恢复任务记录")?
            {
                let job = id.as_str().context("恢复任务 ID 无效")?;
                jobs.insert(job.to_owned(), plan["previous_auto_sync"][job].as_bool());
            }
            Ok(jobs)
        })
    }

    pub fn adopt(root: &Path, tenant: Uuid) -> Result<String> {
        let guard = Self::acquire(root, true)?;
        ensure!(
            !present(&guard.dir.join(STATE))?
                && !present(&guard.dir.join(PENDING))?
                && (!present(&guard.root.join(IDENTITY))? || present(&guard.dir.join(ADOPTING))?),
            "已有维护身份或未完成初始化，拒绝接管"
        );
        let data = mode::enterprise_root(&guard.root)?;
        let lock_path = data.join("cli-instance.lock");
        let _instance = if present(&lock_path)? {
            ensure!(lock_path.symlink_metadata()?.is_file(), "单实例锁路径无效");
            Some(crate::cli_service::lock_instance(&data)?)
        } else {
            None
        };
        let path = data.join("control.sqlite");
        ensure!(path.symlink_metadata()?.is_file(), "控制库路径无效");
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(version == 1, "旧库版本不兼容");
        let check: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        ensure!(
            check == "ok" && !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
            "旧控制库检查失败"
        );
        let boot: String = db.query_row(
            "SELECT b.tenant_id FROM bootstrap b JOIN tenants t ON t.id=b.tenant_id
          JOIN users u ON u.id=b.owner_user_id WHERE b.id=1 AND t.state<>'provisioning'",
            [],
            |r| r.get(0),
        )?;
        ensure!(boot == tenant.to_string(), "首个租户 ID 不匹配");
        let mut tenants = db.prepare("SELECT id,state FROM tenants")?;
        for row in
            tenants.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (id, state) = row?;
            let dir = mode::tenant_path(&data, &id)?;
            ensure!(
                state != "provisioning" && dir.join("sag.sqlite").symlink_metadata()?.is_file(),
                "租户初始化未完成"
            );
            mode::validate_tenant(&dir, &id)?;
        }
        if !present(&guard.dir.join(ADOPTING))? {
            publish(&guard.dir, ADOPTING, &serde_json::to_vec(&guard.record())?)?;
        }
        let r = guard.read_ready(ADOPTING)?;
        guard.commit(ADOPTING)?;
        Ok(r.operation_id)
    }
}
