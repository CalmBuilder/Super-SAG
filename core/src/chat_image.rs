//! Photo attachments for chat.
//!
//! The desktop shell stores selected photos in `<data>/chat-images`; the
//! service reads and normalizes them only for the turn that references them.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use sag_protocol::{photo, runtime::RuntimeSettings, types::ChatImage};
use std::{fs, path::Path};

use crate::conversion::vision;

const MAX_IMAGES: usize = 4;
const DIRECTORY: &str = photo::ATTACHMENT_DIRECTORY;

#[derive(Debug)]
pub(crate) struct Resolved {
    pub meta: ChatImage,
    pub data_url: String,
}

pub(crate) fn valid_id(id: &str) -> bool {
    let Some((stem, extension)) = id.rsplit_once('.') else { return false };
    stem.len() == 32
        && stem.bytes().all(|byte| byte.is_ascii_hexdigit())
        && matches!(
            extension.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif"
        )
}

/// Remove only app-owned files for previously validated, unreferenced ids.
pub(crate) fn discard(data: &Path, ids: &[String]) -> Result<()> {
    ensure!(ids.len() <= MAX_IMAGES && ids.iter().all(|id| valid_id(id)), "照片附件标识无效");
    let _guard = photo::attachment_exclusive_guard(data)?;
    let base = data.join(DIRECTORY);
    for id in ids {
        let stem = id.split('.').next().unwrap_or_default();
        for name in [id.clone(), format!("{stem}.json"), format!("{stem}.preview.png"), format!("{stem}.preview.jpg")] {
            match fs::remove_file(base.join(name)) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

fn display_name(data: &Path, id: &str) -> String {
    let sidecar = data.join(DIRECTORY).join(format!("{}.json", id.split('.').next().unwrap_or_default()));
    fs::read(sidecar)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value["name"].as_str().map(str::to_owned))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "照片".into())
}

pub(crate) fn detect_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some("tiff")
    } else if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && ["heic", "heix", "hevc", "hevx", "mif1", "msf1", "heim", "heis"]
            .iter()
            .any(|brand| &bytes[8..12] == brand.as_bytes())
    {
        Some("heic")
    } else {
        None
    }
}

// HEIF keeps image sizes in ISO BMFF image-property boxes. Inspect the
// declared sizes before handing the file to the platform decoder; that decoder
// remains responsible for decoding the HEIC pixels when the photo is sent.
fn heif_dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    fn boxes(bytes: &[u8], depth: usize, found: &mut Option<(u32, u32)>) -> Result<()> {
        ensure!(depth <= 8, "照片容器层级过深");
        let mut pos = 0usize;
        while pos < bytes.len() {
            ensure!(bytes.len() - pos >= 8, "照片容器无效");
            let size = u32::from_be_bytes(bytes[pos..pos + 4].try_into()?) as u64;
            let kind = &bytes[pos + 4..pos + 8];
            let (size, header) = if size == 1 {
                ensure!(bytes.len() - pos >= 16, "照片容器无效");
                (u64::from_be_bytes(bytes[pos + 8..pos + 16].try_into()?), 16usize)
            } else if size == 0 { ((bytes.len() - pos) as u64, 8) } else { (size, 8) };
            let size = usize::try_from(size).context("照片容器无效")?;
            ensure!(size >= header && size <= bytes.len() - pos, "照片容器无效");
            let payload = &bytes[pos + header..pos + size];
            match kind {
                b"meta" => { ensure!(payload.len() >= 4, "照片容器无效"); boxes(&payload[4..], depth + 1, found)?; }
                b"iprp" | b"ipco" => boxes(payload, depth + 1, found)?,
                b"ispe" => {
                    ensure!(payload.len() >= 12, "无法读取图片尺寸");
                    let width = u32::from_be_bytes(payload[4..8].try_into()?);
                    let height = u32::from_be_bytes(payload[8..12].try_into()?);
                    photo::check_dimensions(width, height)?;
                    if found.is_none() { *found = Some((width, height)); }
                }
                _ => (),
            }
            pos += size;
        }
        Ok(())
    }
    let mut found = None;
    boxes(bytes, 0, &mut found)?;
    found.context("无法读取 HEIC/HEIF 图片尺寸")
}

fn validate_upload(bytes: &[u8], extension: &str) -> Result<(u32, u32)> {
    let canonical = match extension { "jpeg" => "jpg", "tif" => "tiff", "heif" => "heic", value => value };
    ensure!(detect_extension(bytes) == Some(canonical), "照片内容与格式不符");
    if canonical == "heic" { return heif_dimensions(bytes); }
    let dimensions = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format().context("无法读取图片格式")?
        .into_dimensions().context("无法读取图片尺寸")?;
    photo::check_dimensions(dimensions.0, dimensions.1)?;
    image::load_from_memory(bytes).context("无法读取照片")?;
    Ok(dimensions)
}

/// Persist one photo for the web workspace. Desktop uploads are normalized by
/// the Tauri command; this path keeps the original and lets `resolve` create a
/// bounded preview when the photo is sent.
pub(crate) fn store_upload(data: &Path, name: &str, extension: &str, bytes: &[u8], generation: photo::AttachmentGeneration) -> Result<ChatImage> {
    ensure!(bytes.len() <= photo::MAX_BYTES, "照片不得超过 20 MiB");
    ensure!(
        matches!(
            extension,
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif"
        ),
        "不支持的聊天图片格式"
    );
    let (width, height) = validate_upload(bytes, extension)?;
    let _guard = generation.write_guard(data)?;
    let name: String = name
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(120)
        .collect();
    let name = if name.is_empty() { "照片".to_owned() } else { name };
    let base = data.join(DIRECTORY);
    fs::create_dir_all(&base).context("无法创建照片目录")?;
    let stem = uuid::Uuid::new_v4().simple().to_string();
    let id = format!("{stem}.{extension}");
    let path = base.join(&id);
    fs::write(&path, bytes).context("无法保存照片")?;
    if let Err(error) = fs::write(
        base.join(format!("{stem}.json")),
        serde_json::json!({ "name": name }).to_string(),
    ) {
        let _ = fs::remove_file(&path);
        return Err(error).context("无法保存照片信息");
    }
    Ok(ChatImage {
        id,
        name,
        width,
        height,
        path: path.display().to_string(),
    })
}

#[cfg(test)]
pub(crate) fn store(data: &Path, name: &str, extension: &str, bytes: &[u8]) -> Result<ChatImage> {
    store_upload(data, name, extension, bytes, photo::AttachmentGeneration::capture(data)?)
}

/// An original chat upload may need decoding before the browser can display it.
pub(crate) fn draft_preview(data: &Path, path: &Path, runtime: &RuntimeSettings, cancel: &dyn Fn() -> bool) -> Result<Option<String>> {
    let Some(id) = path.file_name().and_then(|name| name.to_str()).filter(|name| valid_id(name)) else { return Ok(None) };
    if data.join(DIRECTORY).canonicalize().ok().as_deref() != path.parent() { return Ok(None) }
    let images = resolve(data, &[id.to_owned()], runtime, cancel)?;
    Ok(images.into_iter().next().map(|photo| photo.data_url))
}

pub(crate) fn resolve(data: &Path, ids: &[String], runtime: &RuntimeSettings, cancel: &dyn Fn() -> bool) -> Result<Vec<Resolved>> {
    if ids.is_empty() { return Ok(Vec::new()); }
    let _guard = photo::attachment_guard(data)?;
    ensure!(ids.len() <= MAX_IMAGES, "每轮最多附加 {MAX_IMAGES} 张照片");
    let base = data.join(DIRECTORY);
    let canonical_base = base.canonicalize().unwrap_or_else(|_| base.clone());
    let mut resolved = Vec::with_capacity(ids.len());
    for id in ids {
        ensure!(valid_id(id), "照片附件标识无效");
        let path = base.join(id);
        ensure!(path.is_file(), "照片附件不存在，请重新选择");
        let canonical = path.canonicalize().context("无法读取照片附件")?;
        ensure!(canonical.starts_with(&canonical_base), "照片附件路径无效");
        let extension = canonical
            .extension()
            .and_then(|value| value.to_str())
            .context("照片附件缺少扩展名")?;
        let raw = photo::read_file(&canonical).context("无法读取照片附件")?;
        let (bytes, mime, width, height) = vision::chat_photo(&raw, extension, runtime, cancel)?;
        // Store a normalized preview next to the original so history can display
        // HEIC and oversized photos without decoding them again.
        let stem = id.split('.').next().unwrap_or_default();
        let extension = if mime == "image/png" { "png" } else { "jpg" };
        let preview = base.join(format!("{stem}.preview.{extension}"));
        fs::write(&preview, &bytes).context("无法保存照片预览")?;
        resolved.push(Resolved {
            meta: ChatImage {
                id: id.clone(),
                name: display_name(data, id),
                width,
                height,
                path: preview.display().to_string(),
            },
            data_url: format!("data:{mime};base64,{}", STANDARD.encode(&bytes)),
        });
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_ids_cannot_escape_the_chat_image_directory() {
        assert!(valid_id("0123456789abcdef0123456789abcdef.jpg"));
        assert!(valid_id("0123456789abcdef0123456789abcdef.heic"));
        assert!(!valid_id("../0123456789abcdef0123456789abcdef.jpg"));
        assert!(!valid_id("0123456789abcdef0123456789abcdef.png.exe"));
        assert!(!valid_id("short.png"));
        assert!(!valid_id("0123456789abcdef0123456789abcdef.svg"));
    }

    #[test]
    fn a_bmp_draft_has_a_browser_preview_before_sending() {
        let dir = tempfile::tempdir().unwrap();
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 2).write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
        let photo = store(dir.path(), "photo.bmp", "bmp", bmp.get_ref()).unwrap();
        let stored = Path::new(&photo.path).canonicalize().unwrap();
        let preview = draft_preview(dir.path(), &stored, &RuntimeSettings::default(), &|| false).unwrap().unwrap();
        assert!(preview.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn resolves_stored_photos_with_a_display_name() {
        let directory = tempfile::tempdir().unwrap();
        let base = directory.path().join(DIRECTORY);
        fs::create_dir_all(&base).unwrap();
        let id = "0123456789abcdef0123456789abcdef.png";
        fs::write(base.join(id), include_bytes!("../assets/image-probe.png")).unwrap();
        fs::write(
            base.join("0123456789abcdef0123456789abcdef.json"),
            r#"{"name":"海边照片"}"#,
        )
        .unwrap();
        let resolved = resolve(directory.path(), &[id.into()], &RuntimeSettings::default(), &|| false).unwrap();
        assert_eq!(resolved[0].meta.name, "海边照片");
        assert!(resolved[0].data_url.starts_with("data:image/png;base64,"));
        assert!(resolved[0].meta.path.ends_with("0123456789abcdef0123456789abcdef.preview.png"));
        assert!(std::path::Path::new(&resolved[0].meta.path).is_file());
        assert!(resolved[0].meta.width > 0 && resolved[0].meta.height > 0);
    }

    #[test]
    fn uploads_are_stored_and_resolved_with_their_name() {
        let directory = tempfile::tempdir().unwrap();
        let png = include_bytes!("../assets/image-probe.png");
        assert_eq!(detect_extension(png), Some("png"));
        let stored = store(directory.path(), "海滩.png", "png", png).unwrap();
        assert_eq!(stored.name, "海滩.png");
        assert_eq!(stored.id.len(), 36);
        assert!(stored.id.ends_with(".png"));
        assert!(std::path::Path::new(&stored.path).is_file());
        let resolved = resolve(directory.path(), &[stored.id.clone()], &RuntimeSettings::default(), &|| false).unwrap();
        assert_eq!(resolved[0].meta.name, "海滩.png");
        assert!(resolved[0].data_url.starts_with("data:image/png;base64,"));
        assert!(resolved[0].meta.width > 0 && resolved[0].meta.height > 0);
    }

    #[test]
    fn unknown_uploads_are_rejected() {
        assert_eq!(detect_extension(b"not a photo"), None);
        let directory = tempfile::tempdir().unwrap();
        assert!(store(directory.path(), "x", "png", b"not a photo").is_err());
        assert!(store(directory.path(), "x", "exe", b"MZ").is_err());
    }

    #[test]
    fn uploads_reject_excessive_dimensions_and_truncated_images_before_writing() {
        let directory = tempfile::tempdir().unwrap();
        let mut png = include_bytes!("../assets/image-probe.png").to_vec();
        png[16..20].copy_from_slice(&10_000u32.to_be_bytes());
        png[20..24].copy_from_slice(&8_001u32.to_be_bytes());
        let mut crc = !0u32;
        for byte in &png[12..29] {
            crc ^= u32::from(*byte);
            for _ in 0..8 { crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1))); }
        }
        png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        assert!(store(directory.path(), "large.png", "png", &png).unwrap_err().to_string().contains("像素"));
        let png = include_bytes!("../assets/image-probe.png");
        assert!(store(directory.path(), "broken.png", "png", &png[..png.len() / 2]).is_err());
        assert!(!directory.path().join(DIRECTORY).exists());
    }

    #[test]
    fn heif_checks_all_declared_image_sizes() {
        fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut result = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
            result.extend_from_slice(kind); result.extend_from_slice(payload); result
        }
        fn image(width: u32, height: u32) -> Vec<u8> {
            let mut payload = vec![0; 4];
            payload.extend_from_slice(&width.to_be_bytes()); payload.extend_from_slice(&height.to_be_bytes());
            atom(b"ispe", &payload)
        }
        fn container(properties: &[u8]) -> Vec<u8> {
            let mut file = atom(b"ftyp", b"heic\0\0\0\0heic");
            let ipco = atom(b"ipco", properties);
            let mut meta = vec![0; 4]; meta.extend_from_slice(&atom(b"iprp", &ipco));
            file.extend_from_slice(&atom(b"meta", &meta)); file
        }
        let valid = container(&image(4032, 3024));
        assert_eq!(validate_upload(&valid, "heic").unwrap(), (4032, 3024));
        let mut properties = image(120, 90); properties.extend(image(10_000, 8_001));
        assert!(validate_upload(&container(&properties), "heic").unwrap_err().to_string().contains("像素"));
        assert!(validate_upload(&valid[..valid.len() - 1], "heic").is_err());
    }

    #[test]
    fn accepts_a_real_heic_photo_without_a_platform_converter() {
        // A 19-by-13 solid-color image generated for this test.
        let image = include_bytes!("../tests/fixtures/chat-photo.heic");
        assert_eq!(detect_extension(image), Some("heic"));
        // The encoder pads its coded image to 64x64 and crops for display.
        assert_eq!(validate_upload(image, "heic").unwrap(), (64, 64));
        let directory = tempfile::tempdir().unwrap();
        let stored = store(directory.path(), "手机照片.heic", "heic", image).unwrap();
        assert!(Path::new(&stored.path).is_file());
        assert!(store(directory.path(), "手机照片.heif", "heif", image).is_ok());
    }

    #[test]
    fn missing_attachments_report_a_readable_error() {
        let directory = tempfile::tempdir().unwrap();
        let error = resolve(
            directory.path(),
            &["0123456789abcdef0123456789abcdef.jpg".into()], &RuntimeSettings::default(), &|| false,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("不存在"), "{error}");
    }
}
