//! The instance key remains outside the data tree and its transfer archives.
use super::*;
#[cfg(target_os = "linux")]
use aes_gcm::{
    aead::{Aead, AeadCore, KeyInit, OsRng, Payload},
    Aes256Gcm, Nonce,
};

#[cfg(target_os = "linux")]
fn cipher(c: &Control, create: bool) -> Result<Aes256Gcm> {
    use std::{fs, io::Write, os::unix::fs::MetadataExt};
    let dir = c.data.with_file_name(format!(
        ".{}.maintenance",
        c.data
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?
    ));
    let file = dir.join("identity.key");
    if create && !file.try_exists()? {
        let mut key = tempfile::NamedTempFile::new_in(&dir)?;
        key.write_all(&Aes256Gcm::generate_key(OsRng))?;
        key.as_file().sync_all()?;
        key.persist_noclobber(&file)?;
        fs::File::open(&dir)?.sync_all()?;
    }
    let meta = fs::symlink_metadata(&file)?;
    if !meta.is_file()
        || meta.mode() & 0o077 != 0
        || meta.nlink() != 1
        || meta.len() != 32
        || meta.uid() != fs::metadata(dir)?.uid()
    {
        return Err(denied());
    }
    Aes256Gcm::new_from_slice(&fs::read(file)?).map_err(|_| denied())
}

#[cfg(target_os = "linux")]
pub(super) fn seal(c: &Control, version: i64, raw: &[u8]) -> Result<Vec<u8>> {
    let nonce = Aes256Gcm::generate_nonce(OsRng);
    let mut out = nonce.to_vec();
    out.extend(
        cipher(c, true)?
            .encrypt(
                &nonce,
                Payload {
                    msg: raw,
                    aad: &version.to_be_bytes(),
                },
            )
            .map_err(|_| denied())?,
    );
    Ok(out)
}
#[cfg(target_os = "linux")]
pub(super) fn open(c: &Control, version: i64, raw: &[u8]) -> Result<Vec<u8>> {
    if raw.len() < 28 {
        return Err(invalid());
    }
    let (nonce, data) = raw.split_at(12);
    cipher(c, false)?
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: data,
                aad: &version.to_be_bytes(),
            },
        )
        .map_err(|_| denied())
}
#[cfg(not(target_os = "linux"))]
pub(super) fn seal(_: &Control, _: i64, _: &[u8]) -> Result<Vec<u8>> {
    Err(denied())
}
#[cfg(not(target_os = "linux"))]
pub(super) fn open(_: &Control, _: i64, _: &[u8]) -> Result<Vec<u8>> {
    Err(denied())
}
