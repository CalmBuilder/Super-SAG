//! Spreadsheet display values and structural checks, confined to read.aggregate.
use super::{ensure, Cow, Result, INCOMPLETE};

/// Decode the converter's table escapes once, *after* splitting columns.
/// A literal backslash was itself escaped. Do not decode user-supplied filters.
pub(super) fn display(cell: &str) -> Cow<'_, str> {
    let mut rest = cell.trim();
    if !rest.contains(['\\', '<', '&']) {
        return Cow::Borrowed(rest);
    }
    let mut text = String::with_capacity(rest.len());
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' if rest
                .starts_with(['\\', '|', '$', ']', '\u{60}', '*', '_', '~', '[', '<', '!']) =>
            {
                text.push(rest.as_bytes()[0] as char);
                rest = &rest[1..];
            }
            '<' if rest.starts_with("br>") => {
                text.push('\n');
                rest = &rest[3..];
            }
            '&' if rest.starts_with("amp;") => {
                text.push('&');
                rest = &rest[4..];
            }
            _ => text.push(c),
        }
    }
    Cow::Owned(text)
}

pub(super) struct Summary {
    notes: Vec<bool>,
    numbered: bool,
}

impl Summary {
    pub fn new(labels: &[&str]) -> Self {
        let notes = labels
            .iter()
            .map(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "备注"
                        | "注释"
                        | "附注"
                        | "说明"
                        | "note"
                        | "notes"
                        | "comment"
                        | "comments"
                        | "remark"
                        | "remarks"
                )
            })
            .collect();
        let numbered = labels.first().is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "序号" | "行号" | "no." | "no" | "#" | "row number"
            )
        });
        Self { notes, numbered }
    }

    pub fn marker(&self, row: &[Cow<'_, str>]) -> Result<Option<usize>> {
        let mut marker = None;
        for (i, value) in row.iter().enumerate() {
            if self.notes[i] || value.len() > 11 {
                continue;
            }
            match value.to_ascii_lowercase().as_str() {
                "小计" | "subtotal" => return Err(INCOMPLETE.into()),
                "合计" | "汇总" | "总计" | "total" | "grand total" => {
                    ensure!(marker.replace(i).is_none(), INCOMPLETE);
                }
                _ => (),
            }
        }
        Ok(marker)
    }

    pub fn only_total(&self, row: &[Cow<'_, str>], marker: usize, amount: usize) -> bool {
        marker != amount
            && row.iter().enumerate().all(|(i, value)| {
                i == marker
                    || i == amount
                    || value.is_empty()
                    || (self.numbered && i == 0 && value.bytes().all(|b| b.is_ascii_digit()))
            })
    }
}

#[derive(Clone, Copy)]
pub(super) enum UnitColumn {
    None,
    At(usize),
    Ambiguous,
}

impl UnitColumn {
    /// Protect requests that omit an explicit unit column. Do not infer
    /// conversions from the numbers, the file name, or particular unit values.
    pub fn detect(labels: &[&str]) -> Self {
        let mut found = Self::None;
        for (i, label) in labels.iter().enumerate() {
            if matches!(
                label.to_ascii_lowercase().as_str(),
                "单位"
                    | "计量单位"
                    | "度量单位"
                    | "币种"
                    | "货币单位"
                    | "货币代码"
                    | "unit"
                    | "units"
                    | "uom"
                    | "unit of measure"
                    | "currency"
                    | "currency code"
            ) {
                if matches!(found, Self::At(_)) {
                    return Self::Ambiguous;
                }
                found = Self::At(i);
            }
        }
        found
    }
}

#[derive(Default)]
pub(super) enum Units {
    #[default]
    Unseen,
    One(String),
    Uncertain,
}

impl Units {
    pub fn observe(&mut self, column: UnitColumn, row: &[Cow<'_, str>]) {
        match column {
            UnitColumn::None => (),
            UnitColumn::Ambiguous => *self = Self::Uncertain,
            UnitColumn::At(i) => {
                let unit = row[i].as_ref();
                if unit.is_empty() || unit.len() > 128 {
                    *self = Self::Uncertain;
                } else if let Self::Unseen = self {
                    *self = Self::One(unit.to_owned());
                } else if self.value() != Some(unit) {
                    *self = Self::Uncertain;
                }
            }
        }
    }

    pub fn ambiguous(&self) -> bool {
        matches!(self, Self::Uncertain)
    }

    pub fn value(&self) -> Option<&str> {
        if let Self::One(unit) = self {
            Some(unit)
        } else {
            None
        }
    }
}
