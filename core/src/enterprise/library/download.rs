use super::*;

/// Apply only to originals after resolving the effective folder grant for this member.
#[derive(Clone, Copy)]
pub(crate) struct DownloadPolicy {
    pub(crate) restricted: bool,
}

impl DownloadPolicy {
    pub(crate) fn load(db: &Connection, tenant: &str) -> Result<Self> {
        let value: i64 = db.query_row(
            "SELECT restrict_original_downloads FROM tenants WHERE id=?",
            [tenant],
            |row| row.get(0),
        )?;
        ensure!(matches!(value, 0 | 1), "部门原件下载策略无效");
        Ok(Self {
            restricted: value == 1,
        })
    }

    pub(crate) fn allows(self, level: i64) -> bool {
        matches!(level, 2 | 3) || (level == 1 && !self.restricted)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadSettings {
    restrict_original_downloads: bool,
    acl_version: i64,
}

impl DownloadSettings {
    fn read(db: &Connection, scope: &Scope) -> Result<Self> {
        if scope.api_key_id.is_some()
            || scope.session.digest.starts_with("online:")
            || !Library::tenant_configuration_allowed(db, scope)?
        {
            return Err(control::denied());
        }
        Ok(Self {
            restrict_original_downloads: DownloadPolicy::load(db, &scope.tenant_id)?.restricted,
            acl_version: scope.acl_version,
        })
    }
}

impl Library {
    pub(crate) fn download_settings(
        &self,
        control: &Control,
        caller: &Scope,
    ) -> Result<DownloadSettings> {
        control.read_browser_snapshot(caller, DownloadSettings::read)
    }

    pub(crate) fn save_download_settings(
        &self,
        control: &Control,
        caller: &Scope,
        input: DownloadSettings,
        request: &str,
    ) -> Result<DownloadSettings> {
        control.write_scoped(caller, |db, scope| {
            let previous = DownloadSettings::read(db, scope)?;
            control::check_version(previous.acl_version, Some(input.acl_version))?;
            if input.restrict_original_downloads == previous.restrict_original_downloads {
                return Ok(previous);
            }
            db.execute(
                "UPDATE tenants SET restrict_original_downloads=? WHERE id=?",
                params![input.restrict_original_downloads, scope.tenant_id],
            )?;
            control::bump_acl(db, &scope.tenant_id)?;
            control::audit(
                db,
                Some(&scope.tenant_id),
                Some(&scope.member_id),
                request,
                "original_download_policy_changed",
                if input.restrict_original_downloads {
                    "off_to_on"
                } else {
                    "on_to_off"
                },
            )?;
            Ok(DownloadSettings {
                acl_version: previous.acl_version + 1,
                ..input
            })
        })
    }

    pub(crate) fn authorized_download(
        &self,
        control: &Control,
        caller: &Scope,
        id: &str,
        revision: Option<&str>,
    ) -> Result<ManagedFile> {
        let (_, access) = self.search_access(control, caller)?;
        let file = access
            .files
            .values()
            .find(|file| file.id == id)
            .ok_or_else(control::missing)?;
        if access.restricted_folders.contains(&file.folder_id) {
            return Err(control::denied());
        }
        if revision.is_some_and(|rev| rev != file.revision.to_string()) {
            return Err(control::Rejected(409, "source_changed", "引用来源已更新").into());
        }
        if checksum(&file.path)? != file.sha256 {
            return Err(control::conflict());
        }
        control.read_scoped(caller, |_, _| Ok(()))?;
        Ok(file.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_policy_is_local_and_uses_the_effective_folder_level() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../control.sql"))?;
        db.execute_batch(
            "INSERT INTO tenants(id,name,state) VALUES('a','A','active'),('b','B','active');
             UPDATE tenants SET restrict_original_downloads=1 WHERE id='a';",
        )?;
        let a = DownloadPolicy::load(&db, "a")?;
        let b = DownloadPolicy::load(&db, "b")?;
        for level in -1..=4 {
            assert_eq!(a.allows(level), matches!(level, 2 | 3));
            assert_eq!(b.allows(level), matches!(level, 1..=3));
        }
        assert!(DownloadPolicy::load(&db, "missing").is_err());
        Ok(())
    }
}
