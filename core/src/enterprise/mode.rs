use anyhow::{bail, ensure, Context, Result};
use sag_protocol::{ENTERPRISE_INSTANCE_MARKER as INSTANCE, ENTERPRISE_TENANT_MARKER as TENANT};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Deserialize, Serialize, PartialEq)]
struct Marker {
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tenant_id: Option<String>,
}

fn exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn validate(dir: &Path, name: &str, tenant_id: Option<&str>) -> Result<()> {
    let path = dir.join(name);
    ensure!(
        path.symlink_metadata().is_ok_and(|meta| meta.is_file()),
        "企业数据目录标识不存在或不可读"
    );
    let marker: Marker = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        marker
            == (Marker {
                version: 1,
                tenant_id: tenant_id.map(str::to_owned)
            }),
        "企业数据目录标识与当前模式或租户不符"
    );
    Ok(())
}

fn mark(dir: &Path, name: &str, tenant_id: Option<&str>) -> Result<()> {
    use std::io::Write;
    let path = dir.join(name);
    let marker = Marker {
        version: 1,
        tenant_id: tenant_id.map(str::to_owned),
    };
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    temporary.write_all(&serde_json::to_vec(&marker)?)?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(&path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
            validate(dir, name, tenant_id)
        }
        Err(error) => Err(error.error.into()),
    }
}

pub(super) fn create_directory(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path)?;
    Ok(())
}

pub(super) fn prepare_root(root: &Path) -> Result<PathBuf> {
    if exists(&root.join(INSTANCE))? {
        return enterprise_root(root);
    }
    sag_protocol::require_personal_data_directory(root)?;
    for file in [
        "sag.sqlite",
        "sag-service.json",
        "http-api.json",
        "cli-access.json",
        "control.sqlite",
    ] {
        ensure!(!exists(&root.join(file))?, "请选择独立的企业数据目录");
    }
    create_directory(root)?;
    let root = root.canonicalize()?;
    mark(&root, INSTANCE, None)?;
    Ok(root)
}

pub(super) fn enterprise_root(root: &Path) -> Result<PathBuf> {
    let root = root.canonicalize().context("找不到企业数据目录")?;
    validate(&root, INSTANCE, None)?;
    Ok(root)
}

pub(super) fn tenant_path(root: &Path, tenant_id: &str) -> Result<PathBuf> {
    let id = Uuid::parse_str(tenant_id).context("租户标识无效")?;
    ensure!(id.to_string() == tenant_id, "租户标识无效");
    Ok(root.join("tenants").join(tenant_id))
}

pub(super) fn prepare_tenant(root: &Path, tenant_id: &str) -> Result<PathBuf> {
    let path = tenant_path(root, tenant_id)?;
    let parent = root.join("tenants");
    create_directory(&parent)?;
    ensure!(
        parent.canonicalize()? == parent,
        "租户目录不在企业数据目录内"
    );
    create_directory(&path)?;
    ensure!(path.canonicalize()? == path, "租户目录不在企业数据目录内");
    if !exists(&path.join(TENANT))? {
        ensure!(
            !exists(&path.join("sag.sqlite"))?,
            "租户目录内存在未登记的索引"
        );
        mark(&path, TENANT, Some(tenant_id))?;
    }
    validate_tenant(&path, tenant_id)?;
    let library = path.join("web-library");
    create_directory(&library)?;
    ensure!(library.canonicalize()? == library, "租户资料目录无效");
    Ok(path)
}

pub(crate) fn validate_tenant(path: &Path, tenant_id: &str) -> Result<()> {
    validate(path, TENANT, Some(tenant_id))?;
    if path.canonicalize()? != path
        || exists(&path.join("sag.sqlite"))?
            && !path.join("sag.sqlite").symlink_metadata()?.is_file()
    {
        bail!("租户资料库路径无效");
    }
    Ok(())
}
