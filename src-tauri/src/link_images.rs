use crate::public_http::PublicDns;
use anyhow::{ensure, Result};
use pulldown_cmark::{Event, LinkType, Parser, Tag};
use reqwest::{Client, Url};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::task::JoinSet;

fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.domain().is_some()
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

pub(super) fn extension(bytes: &[u8]) -> Result<&'static str> {
    if matches!(bytes.get(4..12), Some(b"ftypavif" | b"ftypavis")) {
        return Ok("avif");
    }
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let ext = match reader.format() {
        Some(image::ImageFormat::Png) => "png",
        Some(image::ImageFormat::Jpeg) => "jpg",
        Some(image::ImageFormat::Gif) => "gif",
        Some(image::ImageFormat::WebP) => "webp",
        _ => anyhow::bail!("图片格式不支持"),
    };
    let (width, height) = reader.into_dimensions()?;
    ensure!(
        width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 48_000_000,
        "图片尺寸异常"
    );
    Ok(ext)
}

pub(super) async fn download(client: &Client, url: Url) -> Result<(Vec<u8>, &'static str)> {
    ensure!(allowed(&url), "图片地址无效");
    read_image(client.get(url)).await
}

async fn read_image(request: reqwest::RequestBuilder) -> Result<(Vec<u8>, &'static str)> {
    let mut response = request.send().await?.error_for_status()?;
    ensure!(response.status().is_success(), "图片请求失败");
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 8 * 1024 * 1024,
            "图片超过 8 MiB"
        );
        bytes.extend_from_slice(&chunk);
    }
    let ext = extension(&bytes)?;
    Ok((bytes, ext))
}

async fn store(client: Client, dir: std::path::PathBuf, src: String) -> Result<String> {
    let key = format!("{:x}", Sha256::digest(src.as_bytes()));
    for ext in ["jpg", "png", "gif", "webp", "avif"] {
        let name = format!("{key}.{ext}");
        let path = dir.join(&name);
        if path.try_exists()? {
            let meta = fs::symlink_metadata(&path)?;
            ensure!(
                meta.is_file() && meta.len() <= 8 * 1024 * 1024,
                "本地图片文件异常"
            );
            ensure!(extension(&fs::read(path)?)? == ext, "本地图片格式异常");
            return Ok(name);
        }
    }
    let (bytes, ext) = download(&client, Url::parse(&src)?).await?;
    let name = format!("{key}.{ext}");
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(&bytes)?;
    tmp.persist_noclobber(dir.join(&name))?;
    Ok(name)
}

// Use Markdown source ranges so URLs in examples, links and plain text stay unchanged.
pub(super) fn references(body: &str) -> HashMap<String, Vec<std::ops::Range<usize>>> {
    let mut uses = HashMap::<String, Vec<_>>::new();
    for (event, range) in Parser::new(body).into_offset_iter() {
        let Event::Start(Tag::Image {
            dest_url,
            link_type,
            ..
        }) = event
        else {
            continue;
        };

        let raw = &body[range.clone()];
        let end = match link_type {
            LinkType::Inline => raw.rfind("]("),
            LinkType::Reference | LinkType::Collapsed => raw.rfind("]["),
            LinkType::Shortcut => raw.rfind(']'),
            _ => None,
        };
        if let Some(end) = end {
            uses.entry(dest_url.into_string())
                .or_default()
                .push(range.start + end + 1..range.end);
        }
    }
    uses
}

pub(super) fn public_client() -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .dns_resolver(Arc::new(PublicDns))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() <= 4 && allowed(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .referer(false)
        .timeout(Duration::from_secs(12))
        .build()?)
}

pub(crate) async fn localize(dir: &Path, mut body: String) -> Result<(String, usize)> {
    let mut uses = references(&body);
    let mut missing = 0;
    uses.retain(|url, _| {
        if url.starts_with("http://") {
            missing += 1;
        }
        url.starts_with("https://")
    });
    if uses.is_empty() {
        return Ok((body, missing));
    }
    let assets = dir.join("assets");
    fs::create_dir_all(&assets)?;
    ensure!(fs::symlink_metadata(&assets)?.is_dir(), "图片目录异常");
    let client = public_client()?;
    let mut jobs = JoinSet::new();
    let mut replacements = Vec::new();
    let mut sources = uses.into_iter();
    loop {
        while jobs.len() < 4 {
            let Some((src, ranges)) = sources.next() else {
                break;
            };
            let fetch = store(client.clone(), assets.clone(), src);
            jobs.spawn(async move { (ranges, fetch.await) });
        }
        let Some(result) = jobs.join_next().await else {
            break;
        };
        let (ranges, file) = result?;
        match file {
            Ok(name) => {
                for range in ranges {
                    replacements.push((range, format!("(assets/{name})")))
                }
            }
            Err(err) => {
                // Avoid logging signed image URLs. The next sync retries missing files.
                eprintln!(
                    "图片下载失败：{}",
                    err.downcast_ref::<reqwest::Error>()
                        .map(|e| e.status().map_or("连接失败".to_owned(), |s| s.to_string()))
                        .unwrap_or_else(|| err.to_string())
                );
                missing += 1;
            }
        }
    }
    replacements.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, local) in replacements {
        body.replace_range(range, &local)
    }
    Ok((body, missing))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn link_import_keeps_missing_images_and_reuses_existing_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let src = "https://example.org/figure.png";
        let key = format!("{:x}", Sha256::digest(src.as_bytes()));
        let assets = temp.path().join("assets");
        fs::create_dir(&assets)?;
        image::RgbImage::new(2, 2).save(assets.join(format!("{key}.png")))?;
        let blocked = "![外链](https://127.0.0.1/image.png)";
        let raw = format!("![图]({src})\n\n{blocked}\n\n[来源]({src})\n\n![图二]({src})");
        let (body, missing) = localize(temp.path(), raw).await?;
        assert_eq!(missing, 1);
        assert_eq!(body, format!("![图](assets/{key}.png)\n\n{blocked}\n\n[来源]({src})\n\n![图二](assets/{key}.png)"));
        assert_eq!(fs::read_dir(assets)?.count(), 1);
        Ok(())
    }
}
