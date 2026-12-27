//! Typed measures for the matching rows. A bad cell invalidates its own measure only.
use super::{Cow, Kind, Scalar, UnitColumn, Units};
use rust_decimal::Decimal;
use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Sum,
    Avg,
    Min(Kind),
    Max(Kind),
}
#[derive(Clone, Copy)]
pub(super) struct Measure {
    pub column: usize,
    pub op: Operation,
    pub unit: UnitColumn,
}
impl Measure {
    fn kind(self) -> Kind {
        match self.op {
            Operation::Min(k) | Operation::Max(k) => k,
            _ => Kind::Number,
        }
    }
}

#[derive(Default)]
pub(super) struct Statistics {
    units: Units,
    valid: usize,
    missing: usize,
    invalid: usize,
    sum: Decimal,
    overflow: bool,
    extreme: Option<Scalar>,
    ties: usize,
    first: Vec<usize>,
}

impl Statistics {
    pub fn confirms(&self, raw: &str) -> bool {
        self.valid > 0
            && self.invalid == 0
            && !self.overflow
            && !self.units.ambiguous()
            && Kind::Number.parse(raw) == Some(Scalar::Number(self.sum))
    }
    pub fn add(&mut self, measure: Measure, row: &[Cow<'_, str>], index: usize) {
        let s = &row[measure.column];
        if s.is_empty() {
            self.missing += 1;
            return;
        }
        let Some(value) = measure.kind().parse(s) else {
            self.invalid += 1;
            return;
        };
        self.units.observe(measure.unit, row);
        self.valid += 1;
        match measure.op {
            Operation::Sum | Operation::Avg => {
                let Scalar::Number(n) = value else {
                    unreachable!()
                };
                // Reject loss of significant digits on addition, including scale reduction.
                if let Some(v) = self.sum.checked_add(n).filter(|v| {
                    v.checked_sub(self.sum) == Some(n) && v.checked_sub(n) == Some(self.sum)
                }) {
                    self.sum = v
                } else {
                    self.overflow = true
                }
            }
            Operation::Min(_) | Operation::Max(_) => {
                let better = self.extreme.is_none_or(|old| match measure.op {
                    Operation::Min(_) => value < old,
                    _ => value > old,
                });
                if better {
                    self.extreme = Some(value);
                    self.ties = 0;
                    self.first.clear();
                }
                if self.extreme == Some(value) {
                    self.ties += 1;
                    if self.first.len() < 8 {
                        self.first.push(index);
                    }
                }
            }
        }
    }

    pub fn result(
        &self,
        measure: Measure,
        labels: &[&str],
        group: Option<&str>,
        evidence: &mut Evidence<'_>,
    ) -> Value {
        let op = match measure.op {
            Operation::Sum => "sum",
            Operation::Avg => "avg",
            Operation::Min(_) => "min",
            Operation::Max(_) => "max",
        };
        let column = labels[measure.column];
        let mut out = json!({"op":op,"column":column,"valid":self.valid,"missing":self.missing,"invalid":self.invalid,"value":null});
        if let UnitColumn::At(i) = measure.unit {
            out["unit_column"] = json!(labels[i]);
        }
        if self.units.ambiguous() {
            out["unavailable"] = json!("单位不同、缺失或不明确，仅可比较同单位的数值");
            return out;
        }
        if let Some(unit) = self.units.value() {
            out["unit"] = json!(unit);
        }
        if self.invalid > 0 || self.overflow || self.valid == 0 {
            out["unavailable"] = json!(if self.invalid > 0 {
                "含无法按指定类型或单位解析的值"
            } else if self.overflow {
                "超出十进制精度"
            } else {
                "无有效样本"
            });
            return out;
        }
        let display = match measure.op {
            Operation::Sum => self.sum.normalize().to_string(),
            Operation::Avg => (self.sum / Decimal::from(self.valid))
                .normalize()
                .to_string(),
            Operation::Min(_) | Operation::Max(_) => {
                let mut shown = 0;
                for &row in &self.first {
                    if let Some(source_index) = evidence.include(row) {
                        evidence.locations.push(json!({"source_index":source_index,"op":op,"column":column,"group":group}));
                        shown += 1;
                    }
                }
                out["ties"] = json!(self.ties);
                out["shown"] = json!(shown);
                out["truncated"] = json!(shown < self.ties);
                match self.extreme.unwrap() {
                    Scalar::Number(v) => v.normalize().to_string(),
                    Scalar::Date(d) => d.to_string(),
                }
            }
        };
        out["value"] = json!(display);
        out
    }
}

// Reserve index 0 for the header. The agent links the remaining indices to this turn's sources.
pub(super) struct Evidence<'a> {
    pub rows: Vec<usize>,
    pub locations: Vec<Value>,
    pub table: &'a super::Table,
    pub remaining: usize,
}
impl Evidence<'_> {
    fn include(&mut self, row: usize) -> Option<usize> {
        if let Some(pos) = self.rows.iter().position(|&i| i == row) {
            return Some(pos + 1);
        }
        if self.rows.len() >= 8 {
            return None;
        }
        self.remaining = self
            .remaining
            .checked_sub(self.table.rows[row].len() + self.table.header.len() + 1)?;
        self.rows.push(row);
        Some(self.rows.len())
    }
}
