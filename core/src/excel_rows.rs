//! Reveal Excel rows in memory before passing the workbook to the existing parser.
//! The original file and the visibility of columns and sheets are preserved.
use crate::process_supervisor::{Failure, FailureKind};
use anyhow::{bail, ensure, Context, Result};
use quick_xml::{events::Event, Reader, Writer, XmlVersion};
use std::{
    collections::HashMap,
    io::{Cursor, Read, Seek, SeekFrom, Write},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const OLE_HEADER: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
const PART_LIMIT: u64 = 128 * 1024 * 1024;
const SHEETS_LIMIT: u64 = 512 * 1024 * 1024;

pub(super) fn reveal(bytes: Vec<u8>, check: &impl Fn() -> Result<()>) -> Result<Vec<u8>> {
    if bytes.starts_with(OLE_HEADER) {
        reveal_biff(bytes, check)
    } else {
        reveal_package(bytes, check)
    }
}

fn read_part(reader: impl Read, size: u64, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if size <= limit {
        reader.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 <= limit {
            return Ok(bytes);
        }
    }
    Err(Failure::new(FailureKind::Memory, "Excel 工作表超过解压大小上限").into())
}

#[derive(Clone, Copy)]
enum SheetPart {
    Xml,
    Binary,
}

fn sheet_parts(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    check: &impl Fn() -> Result<()>,
) -> Result<HashMap<String, SheetPart>> {
    let mut parts = HashMap::new();
    let types = match archive.by_name("[Content_Types].xml") {
        Ok(file) => {
            let size = file.size();
            read_part(file, size, PART_LIMIT)?
        }
        Err(zip::result::ZipError::FileNotFound) => return Ok(parts),
        Err(error) => return Err(error.into()),
    };
    let types = xml_text(&types)?;
    let mut reader = Reader::from_reader(types.as_bytes());
    loop {
        check()?;
        match reader.read_event()? {
            Event::Start(tag) | Event::Empty(tag) if tag.local_name().as_ref() == b"Override" => {
                let Some(kind) = tag.try_get_attribute("ContentType")? else {
                    continue;
                };
                let kind = match kind.value.as_ref() {
                    b"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml" => SheetPart::Xml,
                    b"application/vnd.ms-excel.worksheet" => SheetPart::Binary,
                    _ => continue,
                };
                if let Some(name) = tag.try_get_attribute("PartName")? {
                    let name = name
                        .decoded_and_normalized_value(XmlVersion::Implicit1_0, reader.decoder())?;
                    parts.insert(name.trim_start_matches('/').to_owned(), kind);
                }
            }
            Event::Eof => return Ok(parts),
            _ => {}
        }
    }
}

fn reveal_package(bytes: Vec<u8>, check: &impl Fn() -> Result<()>) -> Result<Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).context("无法打开 Excel 工作簿")?;
    if archive.len() > 100_000 {
        return Err(Failure::new(FailureKind::Memory, "Excel 工作簿的包条目超过上限").into());
    }
    let parts = sheet_parts(&mut archive, check)?;
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    let mut total = 0;
    for index in 0..archive.len() {
        check()?;
        let raw = archive.by_index_raw(index)?;
        let kind = parts.get(raw.name()).copied().or_else(|| {
            // Recover standard worksheet paths if the content type is missing.
            let name = raw.name().strip_prefix("xl/worksheets/")?;
            if name.contains('/') {
                return None;
            }
            if name.ends_with(".xml") {
                Some(SheetPart::Xml)
            } else if name.ends_with(".bin") {
                Some(SheetPart::Binary)
            } else {
                None
            }
        });
        let Some(kind) = kind else {
            output.raw_copy_file(raw)?;
            continue;
        };
        drop(raw);
        let sheet = archive.by_index(index)?;
        let name = sheet.name().to_owned();
        let size = sheet.size();
        let mut data = read_part(sheet, size, PART_LIMIT.min(SHEETS_LIMIT - total))?;
        total += data.len() as u64;
        match kind {
            SheetPart::Xml => data = reveal_xml(&data, check)?,
            SheetPart::Binary => reveal_binary(&mut data, check)?,
        }
        output.start_file(
            name,
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(Some(1)),
        )?;
        output.write_all(&data)?;
    }
    Ok(output.finish()?.into_inner())
}

fn xml_text(bytes: &[u8]) -> Result<std::borrow::Cow<'_, str>> {
    let (text, _, malformed) = encoding_rs::UTF_8.decode(bytes);
    ensure!(!malformed, "Excel XML 字符编码无法读取");
    Ok(text)
}

fn reveal_xml(bytes: &[u8], check: &impl Fn() -> Result<()>) -> Result<Vec<u8>> {
    let xml = xml_text(bytes)?;
    let mut reader = Reader::from_reader(xml.as_bytes());
    let mut output = Writer::new(Vec::with_capacity(xml.len()));
    let mut depth = 0usize;
    let mut worksheet = false;
    let mut sheet_data = false;
    let mut nodes = 0;
    loop {
        let mut event = reader.read_event()?;
        nodes += 1;
        if nodes % 1024 == 0 {
            check()?;
        }
        if nodes > 2_000_000 || depth > 256 {
            return Err(Failure::new(FailureKind::Memory, "Excel XML 结构超过上限").into());
        }
        if let Event::Start(tag) = &event {
            if depth == 0 {
                worksheet = tag.local_name().as_ref() == b"worksheet";
            }
            if depth == 1 {
                sheet_data = worksheet && tag.local_name().as_ref() == b"sheetData";
            }
        }
        if let Event::Start(tag) | Event::Empty(tag) = &mut event {
            if depth == 2
                && sheet_data
                && tag.local_name().as_ref() == b"row"
                && tag.try_get_attribute("hidden")?.is_some()
            {
                let original = tag.clone();
                tag.clear_attributes();
                for attribute in original.attributes() {
                    let attribute = attribute?;
                    if attribute.key.as_ref() != b"hidden" {
                        tag.push_attribute(attribute);
                    }
                }
            }
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Eof => break,
            _ => {}
        }
        output.write_event(event)?;
    }
    let data = output.into_inner();
    // If the document declared UTF-16, keep the encoding and byte order.
    if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
        let (bom, little_endian) = (&bytes[..2], bytes[0] == 0xff);
        let mut utf16 = bom.to_vec();
        for unit in std::str::from_utf8(&data)?.encode_utf16() {
            utf16.extend_from_slice(&if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        Ok(utf16)
    } else {
        Ok(data)
    }
}

fn reveal_binary(mut sheet: &mut [u8], check: &impl Fn() -> Result<()>) -> Result<()> {
    let mut count = 0;
    while !sheet.is_empty() {
        count += 1;
        if count % 4096 == 0 {
            check()?;
        }
        // XLSB record headers use up to two bytes for the type and four for the payload size.
        let (kind, type_len) = binary_field(sheet, 2)?;
        let (size, size_len) = binary_field(&sheet[type_len..], 4)?;
        let data = sheet
            .get_mut(type_len + size_len..)
            .context("Excel 二进制记录缺少数据")?;
        ensure!(size <= data.len(), "Excel 二进制记录超出工作表边界");
        let (payload, rest) = data.split_at_mut(size);
        if kind == 0 {
            // BrtRowHdr.fDyZero at bit 4 of the row flags byte.
            let flags = payload.get_mut(11).context("Excel 二进制行记录不完整")?;
            *flags &= !0x10;
        }
        sheet = rest;
    }
    Ok(())
}

fn binary_field(data: &[u8], limit: usize) -> Result<(usize, usize)> {
    let mut value = 0;
    for (index, byte) in data.iter().copied().take(limit).enumerate() {
        value |= usize::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
    }
    bail!("Excel 二进制记录头不完整")
}

fn reveal_biff(bytes: Vec<u8>, check: &impl Fn() -> Result<()>) -> Result<Vec<u8>> {
    let mut workbook = cfb::CompoundFile::open(Cursor::new(bytes))?;
    if workbook.is_stream("/EncryptedPackage") {
        return Err(Failure::new(FailureKind::Exit, "文档已加密，无法转换").into());
    }
    let name = if workbook.is_stream("/Workbook") {
        "/Workbook"
    } else {
        "/Book"
    };
    let mut stream = workbook
        .open_stream(name)
        .context("无法读取 Excel 工作簿流")?;
    let size = stream.len();
    let mut data = read_part(&mut stream, size, PART_LIMIT)?;
    let mut records = data.as_mut_slice();
    let mut count = 0;
    while records.len() >= 4 {
        count += 1;
        if count % 4096 == 0 {
            check()?;
        }
        let kind = u16::from_le_bytes([records[0], records[1]]);
        let size = u16::from_le_bytes([records[2], records[3]]) as usize;
        ensure!(size <= records.len() - 4, "Excel 行记录超出工作簿边界");
        let (payload, rest) = records[4..].split_at_mut(size);
        if kind == 0x002f {
            return Err(Failure::new(FailureKind::Exit, "文档已加密，无法转换").into());
        }
        if kind == 0x0208 && payload.len() >= 16 {
            // BIFF8 Row.fDyZero at bit 5 of the row flags byte.
            payload[12] &= !0x20;
        }
        records = rest;
    }
    stream.seek(SeekFrom::Start(0))?;
    stream.write_all(&data)?;
    stream.flush()?;
    drop(stream);
    Ok(workbook.into_inner().into_inner())
}
