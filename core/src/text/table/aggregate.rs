//! Statistics over a single authorized conversion, using exactly the reader's row spans.
mod cells_view;
mod numbers;
use super::{cells, Table};
use cells_view::{display, Summary, UnitColumn, Units};
use numbers::{Evidence, Measure, Operation, Statistics};
use std::borrow::Cow;

pub(crate) struct Report {
    pub data: Value,
    pub rows: Vec<usize>,
    pub locations: Vec<Value>,
}
use anyhow::{ensure, Result};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Aggregate {
    pub expected_version: String,
    #[serde(default)]
    filters: Vec<Filter>,
    group_by: Option<String>,
    metrics: Vec<Metric>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Filter {
    Eq {
        column: String,
        value: String,
    },
    In {
        column: String,
        values: Vec<String>,
    },
    Prefix {
        column: String,
        value: String,
    },
    Gt {
        column: String,
        kind: Kind,
        value: String,
    },
    Gte {
        column: String,
        kind: Kind,
        value: String,
    },
    Lt {
        column: String,
        kind: Kind,
        value: String,
    },
    Lte {
        column: String,
        kind: Kind,
        value: String,
    },
    Range {
        column: String,
        kind: Kind,
        lower: String,
        upper: String,
        include_lower: bool,
        include_upper: bool,
    },
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Number,
    Date,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Scalar {
    Number(Decimal),
    Date(NaiveDate),
}
impl Kind {
    fn parse(self, s: &str) -> Option<Scalar> {
        match self {
            Self::Number => {
                if s.is_empty()
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
                {
                    return None;
                }
                Decimal::from_str_exact(s).ok().map(Scalar::Number)
            }
            Self::Date => {
                if s.get(..4)?.bytes().all(|b| b.is_ascii_digit()) && s.len() <= 10 {
                    ["%Y-%m-%d", "%Y/%m/%d"]
                        .iter()
                        .find_map(|f| NaiveDate::parse_from_str(s, f).ok())
                        .map(Scalar::Date)
                } else {
                    None
                }
            }
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Scope {
    Group,
    All,
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Metric {
    Count {},
    Sum {
        column: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit_column: Option<String>,
    },
    Avg {
        column: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit_column: Option<String>,
    },
    Min {
        column: String,
        kind: Kind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit_column: Option<String>,
    },
    Max {
        column: String,
        kind: Kind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit_column: Option<String>,
    },
    CountDistinct {
        column: String,
        scope: Scope,
    },
}

// Only these fixed strings may cross the tenant boundary. Never echo a path or cell.
#[derive(Debug)]
pub(crate) struct Problem(pub &'static str);
impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Problem {}
pub(crate) const STALE: Problem = Problem("文件版本或可读范围已变化，请重新提问");
pub(crate) const INVALID: Problem = Problem("统计参数无效，请核对条件、指标与分组范围");
pub(crate) const INCOMPLETE: Problem =
    Problem("无法确认单一完整明细表，请核对表头、合并单元格和汇总范围");
const MULTIPLE_TABLES: Problem = Problem(concat!(
    "检测到多个表格，不能在此文件上直接统计。若用户未限定文件，可在授权范围内核对其他单表的时间、字段和覆盖范围，",
    "仅统计能独立覆盖问题的明细，不要合并重复资料或用局部行推算。"
));
pub(super) const GROUP_LIMIT: Problem = Problem(concat!(
    "分组超过 32 类，未返回局部结果。若只问指定类别，用 aggregate.filters 限定范围，同列多个值用 in 和 values。",
    "只求合计时省略 group_by，取 all 对应指标。不得为绕过限制而缩小用户要求的范围。"
));

pub(crate) fn single_table(tables: &[Table]) -> Result<&Table> {
    match tables {
        [table] => Ok(table),
        [] => Err(INCOMPLETE.into()),
        _ => Err(MULTIPLE_TABLES.into()),
    }
}

const COLUMN: Problem = Problem("统计列不存在，请核对本轮表头，不要把缺列解释为零");
const LIMIT: Problem = Problem("统计超限，请缩小范围，不能使用局部结果");

enum Test<'a> {
    Eq(&'a str),
    In(&'a [String]),
    Prefix(&'a str),
    Range(Kind, Option<Scalar>, Option<Scalar>, bool, bool),
}
impl Test<'_> {
    fn matches(&self, s: &str) -> Result<bool> {
        Ok(match self {
            Self::Eq(v) => s == *v,
            Self::In(v) => v.iter().any(|item| item == s),
            Self::Prefix(v) => s.starts_with(v),
            Self::Range(kind, low, high, left, right) => {
                if s.is_empty() {
                    return Ok(false);
                }
                let x = kind.parse(s).ok_or(Problem(
                    "筛选列含无法判定的数值、单位或日期，不能确定完整结果",
                ))?;
                low.is_none_or(|v| x > v || *left && x == v)
                    && high.is_none_or(|v| x < v || *right && x == v)
            }
        })
    }
}

#[derive(Default)]
struct Bucket<'a> {
    rows: usize,
    stats: Vec<Statistics>,
    distinct: BTreeMap<usize, HashSet<Cow<'a, str>>>,
    missing: BTreeMap<usize, usize>,
}
impl<'a> Bucket<'a> {
    fn add(&mut self, row: &[Cow<'a, str>], keys: &[usize], measures: &[Measure], index: usize) {
        if self.rows == 0 {
            self.stats.resize_with(measures.len(), Statistics::default);
        }
        for (stat, m) in self.stats.iter_mut().zip(measures) {
            stat.add(*m, row, index);
        }
        self.rows += 1;
        for &i in keys {
            if row[i].is_empty() {
                *self.missing.entry(i).or_default() += 1;
            } else {
                self.distinct.entry(i).or_default().insert(row[i].clone());
            }
        }
    }
    fn result(
        &self,
        labels: &[&str],
        keys: &[usize],
        measures: &[Measure],
        group: Option<&str>,
        evidence: &mut Evidence<'_>,
    ) -> Value {
        let distinct=keys.iter().map(|i|{
            let missing=self.missing.get(i).copied().unwrap_or(0);
            let known=self.distinct.get(i).map_or(0,HashSet::len);
            // Missing keys obscure the full distinct count, never the number of populated rows.
            json!({
                "column": labels[*i],
                "nonempty_rows": self.rows - missing,
                "missing": missing,
                "known": known,
                "count": (missing == 0).then_some(known)
            })
        }).collect::<Vec<_>>();
        let mut result = json!({"rows":self.rows,"distinct":distinct});
        if !measures.is_empty() {
            let empty = Statistics::default();
            result["measures"] = Value::Array(
                measures
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        self.stats
                            .get(i)
                            .unwrap_or(&empty)
                            .result(*m, labels, group, evidence)
                    })
                    .collect(),
            );
        }
        result
    }
}

fn unique(labels: &[&str], field: &str) -> Result<usize> {
    let mut indices = labels
        .iter()
        .enumerate()
        .filter(|(_, s)| **s == field.trim());
    let (i, _) = indices.next().ok_or(COLUMN)?;
    ensure!(!field.trim().is_empty() && field.len() <= 512, COLUMN);
    ensure!(
        indices.next().is_none(),
        Problem(
            "重名列无法唯一定位。请说明同名列及其差别，不能按位置猜列、任选一列或报告唯一统计值"
        )
    );
    Ok(i)
}

/// Conversion can hide a total's label but retain its numeric cells. Compare
/// against the unfiltered table, never the subset selected for this request.
pub(super) fn reconciled_footer(
    source: &str,
    table: &Table,
    labels: &[&str],
    check: &impl Fn() -> Result<()>,
) -> Result<bool> {
    let Some((last, details)) = table.rows.split_last() else { return Ok(false) };
    if details.len() < 2 {
        return Ok(false);
    }
    let tail: Vec<_> = cells(&source[last.clone()]).map(display).collect();
    ensure!(tail.len() == labels.len(), INCOMPLETE);
    if !tail.iter().any(|s| s.is_empty()) {
        return Ok(false);
    }
    let mut sums = Vec::new();
    let unit = UnitColumn::detect(labels);
    for (column, value) in tail.iter().enumerate() {
        if value.is_empty() {
            continue;
        }
        let Some(Scalar::Number(n)) = Kind::Number.parse(value) else {
            // Explicit labels are checked by Summary::marker in the main pass.
            return Ok(false);
        };
        sums.push((Measure { column, unit, op: Operation::Sum }, Statistics::default(), n));
    }
    if sums.is_empty() {
        return Ok(false);
    }
    // At least one normally populated text column must vanish on this row.
    // A repeated numeric value or a missing identifier alone is insufficient.
    let mut anchors: Vec<_> = (0..labels.len()).filter(|&i| tail[i].is_empty()).collect();
    for (index, span) in details.iter().enumerate() {
        check()?;
        let row: Vec<_> = cells(&source[span.clone()]).map(display).collect();
        ensure!(row.len() == labels.len(), INCOMPLETE);
        anchors.retain(|&i| !row[i].is_empty() && Kind::Number.parse(&row[i]).is_none());
        if anchors.is_empty() {
            return Ok(false);
        }
        for (measure, stat, _) in &mut sums {
            stat.add(*measure, &row, index);
        }
    }
    let mut matched = HashSet::new();
    let mut complete = true;
    for (measure, stat, value) in sums {
        if !stat.confirms(&tail[measure.column]) {
            complete = false;
        } else if !value.is_zero() {
            matched.insert(value);
        }
    }
    if matched.is_empty() {
        return Ok(false);
    }
    ensure!(complete && matched.len() >= 2,
        Problem("末行可能含无标签汇总，无法确认明细范围。请核对末行，不要把合计再计入明细"));
    Ok(true)
}


impl Aggregate {
    pub(crate) fn run(
        &self,
        source: &str,
        table: &Table,
        check: &impl Fn() -> Result<()>,
    ) -> Result<Report> {
        ensure!(table.html.is_none(), INCOMPLETE);
        ensure!(serde_json::to_vec(self)?.len() <= 8192, LIMIT);
        ensure!(source[table.end..].trim().is_empty(), INCOMPLETE);
        let head = source[table.start..].lines().next().ok_or(INCOMPLETE)?;
        ensure!(table.header.lines().next() == Some(head), INCOMPLETE);
        let names: Vec<_> = cells(head).map(display).collect();
        let labels: Vec<_> = names.iter().map(|s| s.as_ref()).collect();
        let inferred_first = table.group_labels.iter().any(Option::is_some);
        let column = |name: &str| {
            let i = unique(&labels, name)?;
            // The reader can supply a missing label from a previous row.
            // Never use that label as data, or invalidate unrelated columns.
            ensure!(i != 0 || !inferred_first, INCOMPLETE);
            Ok::<_, anyhow::Error>(i)
        };
        let summary = Summary::new(&labels);
        let implicit_unit = UnitColumn::detect(&labels);
        let unit_for = |unit: &Option<String>, field: usize| -> Result<UnitColumn> {
            if let Some(name) = unit {
                let i = column(name)?;
                ensure!(field != i, INVALID);
                Ok(UnitColumn::At(i))
            } else {
                Ok(implicit_unit)
            }
        };
        ensure!(
            self.filters.len() <= 12 && (1..=8).contains(&self.metrics.len()),
            INVALID
        );
        let group = self.group_by.as_deref().map(column).transpose()?;
        let mut measures = vec![];
        let mut global_keys = vec![];
        let mut group_keys = vec![];
        for metric in &self.metrics {
            match metric {
                Metric::Count {} => (),
                Metric::Sum {
                    column: c,
                    unit_column,
                }
                | Metric::Avg {
                    column: c,
                    unit_column,
                } => {
                    let i = column(c)?;
                    measures.push(Measure {
                        column: i,
                        op: if matches!(metric, Metric::Sum { .. }) {
                            Operation::Sum
                        } else {
                            Operation::Avg
                        },
                        unit: unit_for(unit_column, i)?,
                    });
                }
                Metric::Min {
                    column: c,
                    kind,
                    unit_column,
                }
                | Metric::Max {
                    column: c,
                    kind,
                    unit_column,
                } => {
                    let i = column(c)?;
                    let unit = match kind {
                        Kind::Number => unit_for(unit_column, i)?,
                        Kind::Date => {
                            ensure!(unit_column.is_none(), INVALID);
                            UnitColumn::None
                        }
                    };
                    measures.push(Measure {
                        column: i,
                        op: if matches!(metric, Metric::Min { .. }) {
                            Operation::Min(*kind)
                        } else {
                            Operation::Max(*kind)
                        },
                        unit,
                    });
                }
                Metric::CountDistinct {
                    column: name,
                    scope,
                } => {
                    let i = column(name)?;
                    let keys = match scope {
                        Scope::Group => {
                            ensure!(group.is_some(), INVALID);
                            &mut group_keys
                        }
                        Scope::All => &mut global_keys,
                    };
                    ensure!(!keys.contains(&i), INVALID);
                    keys.push(i);
                }
            }
        }
        let mut tests = vec![];
        for filter in &self.filters {
            tests.push(match filter {
                Filter::Eq { column: c, value } => (column(c)?, Test::Eq(value)),
                Filter::Prefix { column: c, value } => {
                    ensure!(!value.is_empty(), INVALID);
                    (column(c)?, Test::Prefix(value))
                }
                Filter::In { column: c, values } => {
                    ensure!((1..=64).contains(&values.len()), INVALID);
                    (column(c)?, Test::In(values))
                }
                Filter::Gt {
                    column: c,
                    kind,
                    value,
                }
                | Filter::Gte {
                    column: c,
                    kind,
                    value,
                } => {
                    let low = kind.parse(value).ok_or(INVALID)?;
                    (
                        column(c)?,
                        Test::Range(
                            *kind,
                            Some(low),
                            None,
                            matches!(filter, Filter::Gte { .. }),
                            false,
                        ),
                    )
                }
                Filter::Lt {
                    column: c,
                    kind,
                    value,
                }
                | Filter::Lte {
                    column: c,
                    kind,
                    value,
                } => {
                    let high = kind.parse(value).ok_or(INVALID)?;
                    (
                        column(c)?,
                        Test::Range(
                            *kind,
                            None,
                            Some(high),
                            false,
                            matches!(filter, Filter::Lte { .. }),
                        ),
                    )
                }
                Filter::Range {
                    column: c,
                    kind,
                    lower,
                    upper,
                    include_lower,
                    include_upper,
                } => {
                    let low = kind.parse(lower).ok_or(INVALID)?;
                    let high = kind.parse(upper).ok_or(INVALID)?;
                    ensure!(low <= high, INVALID);
                    (
                        column(c)?,
                        Test::Range(*kind, Some(low), Some(high), *include_lower, *include_upper),
                    )
                }
            });
        }
        // A definite mismatch rules out the row even if another condition is unknown.
        let mut all = Bucket::default();
        let mut groups = BTreeMap::<Cow<str>, Bucket>::new();
        let mut blanks = Bucket::default();
        let implicit_total = reconciled_footer(source, table, &labels, check)?;
        let mut verified_total = implicit_total;
        let mut empty_range_cells = 0;
        let mut numeric_units = Units::default();
        let has_numeric_range = tests
            .iter()
            .any(|(_, t)| matches!(t, Test::Range(Kind::Number, ..)));
        let details = &table.rows[..table.rows.len() - usize::from(implicit_total)];
        'rows: for (index, span) in details.iter().enumerate() {
            check()?;
            let row: Vec<_> = cells(&source[span.clone()]).map(display).collect();
            ensure!(
                row.len() == labels.len() && row != names && row.iter().any(|c| !c.is_empty()),
                INCOMPLETE
            );
            if let Some(marker) = summary.marker(&row)? {
                // A total must be independently reproducible from all prior
                // details, with no unexplained populated cells.
                ensure!(
                    index + 1 == table.rows.len()
                        && self.filters.is_empty()
                        && group.is_none()
                        && measures.iter().zip(&all.stats).any(|(m, stat)| {
                            matches!(m.op, Operation::Sum)
                                && summary.only_total(&row, marker, m.column)
                                && stat.confirms(&row[m.column])
                        }),
                    INCOMPLETE
                );
                verified_total = true;
                continue;
            }
            let mut unknown = None;
            if tests
                .iter()
                .any(|(i, test)| matches!(test, Test::Range(..)) && row[*i].is_empty())
            {
                empty_range_cells += 1;
            }
            // Apply text and date restrictions first. A numeric threshold
            // must not silently select a single unit from a mixed range.
            if has_numeric_range {
                let mut comparable = false;
                for (i, test) in &tests {
                    if matches!(test, Test::Range(Kind::Number, ..)) {
                        comparable |= !row[*i].is_empty();
                    } else if matches!(test.matches(&row[*i]), Ok(false)) {
                        continue 'rows;
                    }
                }
                if comparable {
                    numeric_units.observe(implicit_unit, &row);
                    ensure!(
                        !numeric_units.ambiguous(),
                        Problem("数值范围涉及不同或不明单位，请先限定同一单位")
                    );
                }
            }
            for (i, test) in &tests {
                match test.matches(&row[*i]) {
                    Ok(false) => continue 'rows,
                    Ok(true) => (),
                    Err(e) => unknown = Some(e),
                }
            }
            if let Some(e) = unknown {
                return Err(e);
            }
            all.add(&row, &global_keys, &measures, index);
            if let Some(i) = group {
                let value = &row[i];
                ensure!(value.chars().count() <= 64, LIMIT);
                if value.is_empty() {
                    blanks.add(&row, &group_keys, &measures, index);
                } else {
                    groups.entry(value.clone()).or_default().add(
                        &row,
                        &group_keys,
                        &measures,
                        index,
                    );
                    ensure!(groups.len() <= 32, GROUP_LIMIT);
                }
            }
        }
        let mut evidence = Evidence {
            table,
            rows: vec![],
            locations: vec![],
            remaining: 10_000usize.saturating_sub(head.len()),
        };
        let total = all.result(&labels, &global_keys, &measures, None, &mut evidence);
        let mut rows = Vec::new();
        for (value, bucket) in &groups {
            let statistics =
                bucket.result(&labels, &group_keys, &measures, Some(value), &mut evidence);
            rows.push(json!({"value":value,"statistics":statistics}));
        }
        let blank =
            group.map(|_| blanks.result(&labels, &group_keys, &measures, Some(""), &mut evidence));
        let data = json!({"filters":self.filters,"group_by":self.group_by,"metrics":self.metrics,
            "scanned":table.rows.len()-usize::from(verified_total),"confirmed_total_excluded":verified_total,
            "empty_range_rows":empty_range_cells,"all":total,"groups":rows,"blank":blank});
        ensure!(serde_json::to_vec(&data)?.len() <= 48_000, LIMIT);
        Ok(Report {
            data,
            rows: evidence.rows,
            locations: evidence.locations,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const DATA:&str="|path|key|n|date|\n|---|---|---|---|\n|A|01|10.0|2026-01-01|\n|A|01|0|2026/01/02|\n|B|01|-2.5|2026-01-03|\n|B|1||2026-01-04|\n||02|5|2026-01-05|\n";
    fn scan(data: &str, filters: Value) -> Result<Value> {
        let request: Aggregate = serde_json::from_value(json!({
            "expected_version":"test","filters":filters,"group_by":"path",
            "metrics":[{"op":"count"},{"op":"count_distinct","column":"key","scope":"all"},
            {"op":"count_distinct","column":"key","scope":"group"}]}))?;
        let tables = super::super::parse(data, Path::new("fixture.xlsx.md"));
        Ok(request.run(data, &tables[0], &|| Ok(()))?.data)
    }
    #[test]
    fn populated_rows_are_local_to_the_key_and_bucket() {
        let data = DATA.replace("B|1|", "B||").replace("B|01|", "B||");
        let value = scan(&data, json!([])).unwrap();
        let key = |path: &str| value.pointer(path).unwrap()["distinct"][0].clone();
        assert_eq!(key("/all"), json!({
            "column":"key", "nonempty_rows":3, "missing":2, "known":2, "count":null
        }));
        assert_eq!(key("/groups/0/statistics"), json!({
            "column":"key", "nonempty_rows":2, "missing":0, "known":1, "count":1
        }));
        assert_eq!(key("/groups/1/statistics"), json!({
            "column":"key", "nonempty_rows":0, "missing":2, "known":0, "count":null
        }));
        assert_eq!(key("/blank")["nonempty_rows"], 1);
        let empty = scan(&data, json!([{"op":"eq","column":"path","value":"Z"}])).unwrap();
        assert_eq!(empty["all"]["distinct"][0], json!({
            "column":"key", "nonempty_rows":0, "missing":0, "known":0, "count":0
        }));
    }

    #[test]
    fn groups_are_independent_and_blanks_are_included_in_total() {
        let v = scan(DATA, json!([])).unwrap();
        assert_eq!(v["all"]["rows"], 5);
        assert_eq!(v["all"]["distinct"][0]["count"], 3);
        assert_eq!(v["groups"][0]["statistics"]["distinct"][0]["count"], 1);
        assert_eq!(v["groups"][1]["statistics"]["distinct"][0]["count"], 2);
        assert_eq!(v["blank"]["rows"], 1);
        let v = scan(&DATA.replace("B|1|", "B||"), json!([])).unwrap();
        assert_eq!(
            v["all"]["distinct"][0],
            json!({"column":"key","known":2,"count":null,"nonempty_rows":4,"missing":1})
        );
        assert_eq!(v["groups"][0]["statistics"]["distinct"][0]["count"], 1);
        assert!(v["groups"][1]["statistics"]["distinct"][0]["count"].is_null());
    }

    #[test]
    fn grouping_does_not_restrict_the_selected_total() {
        let data = DATA.replace("||02|", "|C|02|");
        let full = scan(&data, json!([])).unwrap();
        let selected = scan(
            &data,
            json!([{"column":"path","op":"in","values":["A","B"]}]),
        )
        .unwrap();

        // Grouping alone includes C. Filtering keeps the same A and B groups
        // while changing the overall row count and global distinct count.
        assert_eq!(full["groups"].as_array().unwrap().len(), 3);
        assert_eq!(selected["groups"].as_array().unwrap().len(), 2);
        for group in selected["groups"].as_array().unwrap() {
            assert!(full["groups"].as_array().unwrap().contains(group));
        }
        assert_eq!(full["all"]["rows"], 5);
        assert_eq!(selected["all"]["rows"], 4);
        assert_eq!(full["all"]["distinct"][0]["count"], 3);
        assert_eq!(selected["all"]["distinct"][0]["count"], 2);
    }

    #[test]
    fn conditions_preserve_text_and_range_boundaries() {
        for (op, expected) in [("gt", 2), ("gte", 3), ("lt", 1), ("lte", 2)] {
            let v = scan(
                DATA,
                json!([{"op":op,"kind":"number","column":"n","value":"0"}]),
            )
            .unwrap();
            assert_eq!(v["all"]["rows"], expected);
        }
        let count = |f| scan(DATA, f).unwrap()["all"]["rows"].as_u64().unwrap();
        assert_eq!(count(json!([{"column":"key","op":"eq","value":"01"}])), 3);
        assert_eq!(
            count(
                json!([{"column":"key","op":"prefix","value":"0"},{"op":"in","column":"path","values":["A","B"]}])
            ),
            3
        );
        assert_eq!(
            count(json!([{"column":"key","op":"eq","value":"absent"}])),
            0
        );
        let range = json!({"column":"n","op":"range","kind":"number","lower":"0","upper":"10","include_lower":true,"include_upper":false});
        assert_eq!(count(json!([range])), 2);
        assert_eq!(
            count(
                json!([{"column":"date","op":"range","kind":"date","lower":"2026-01-02","upper":"2026-01-04","include_lower":true,"include_upper":true}])
            ),
            3
        );
        assert!(scan(&DATA.replace("10.0", "10 USD"), json!([range])).is_err());
        assert!(scan(DATA, json!([{"column":"n","op":"range","lower":"0"}])).is_err());
        assert!(scan(
            DATA,
            json!([{"column":"key","op":"eq","value":"1","sql":"x"}])
        )
        .is_err());
        assert!(scan(&DATA.replace("|n|", "|key|"), json!([])).is_err());
        assert!(scan(&DATA.replace("B|1", "Total|1"), json!([])).is_err());
    }

    #[test]
    fn group_limit_does_not_count_missing_and_never_returns_partial_counts() {
        let mut data = DATA.to_owned();
        for i in 0..30 {
            data.push_str(&format!("|C{i}|01|1|2026-01-01|\n"));
        }
        assert_eq!(
            scan(&data, json!([])).unwrap()["groups"]
                .as_array()
                .unwrap()
                .len(),
            32
        );
        data.push_str("|overflow|02|1|2026-01-02|\n");
        let error = scan(&data, json!([])).unwrap_err();
        assert_eq!(error.downcast_ref::<Problem>().unwrap().0, GROUP_LIMIT.0);
        let filtered = scan(&data, json!([{"op":"in","column":"path","values":["A","B"]}])).unwrap();
        assert_eq!(filtered["all"]["rows"], 4);
        assert_eq!(filtered["groups"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn only_confirmed_multiple_tables_suggest_an_alternative() {
        let path = Path::new("private.xlsx.md");
        let tables = super::super::parse(&format!("{DATA}\n{DATA}"), path);
        assert_eq!(tables.len(), 2);
        assert!(single_table(&tables[..1]).is_ok());
        for (input, expected) in [(&tables[..0], INCOMPLETE), (&tables[..], MULTIPLE_TABLES)] {
            let error = single_table(input).err().unwrap();
            assert_eq!(error.downcast_ref::<Problem>().unwrap().0, expected.0);
        }
    }

    fn numeric(data: &str, metrics: Value) -> Result<Report> {
        let q: Aggregate =
            serde_json::from_value(json!({"expected_version":"v","metrics":metrics}))?;
        let t = super::super::parse(data, Path::new("table.xlsx.md"));
        q.run(data, &t[0], &|| Ok(()))
    }

    #[test]
    fn numeric_footer_is_reconciled_before_filtering_and_counting() {
        let src = "|item|type|fee|tax|\n|---|---|---|---|\n|a|one|1.1|0.1|\n|b|two|2.3|0.2|\n|||3.4|0.3|";
        let metrics = json!([{"op":"sum","column":"fee"},{"op":"count"}]);
        let data = numeric(src, metrics.clone()).unwrap().data;
        assert_eq!(data["scanned"], 2);
        assert_eq!(data["all"]["rows"], 2);
        assert_eq!(data["all"]["measures"][0]["value"], "3.4");
        assert_eq!(data["confirmed_total_excluded"], true);
        let request: Aggregate = serde_json::from_value(json!({
            "expected_version":"test","filters":[{"column":"type","op":"eq","value":"one"}],
            "group_by":"item","metrics":metrics
        })).unwrap();
        let table = &super::super::parse(src, Path::new("test.xlsx.md"))[0];
        let out = request.run(src, table, &|| Ok(())).unwrap().data;
        assert_eq!(out["scanned"], 2);
        assert_eq!(out["all"]["rows"], 1);
        assert_eq!(out["all"]["measures"][0]["value"], "1.1");
        assert!(numeric(&src.replace("3.4|0.3", "3.4|0.4"), metrics).is_err());
    }

    #[test]
    fn incomplete_rows_are_not_automatically_totals() {
        let details = "|item|a|b|\n|---|---|---|\n|x|1|2|\n|y|2|4|\n";
        let count = json!([{"op":"count"}]);
        for row in ["||12|50|", "|z|3|6|", "||0|0|"] {
            let data = numeric(&format!("{details}{row}"), count.clone()).unwrap().data;
            assert_eq!(data["all"]["rows"], 3);
            assert_eq!(data["confirmed_total_excluded"], false);
        }
        assert!(numeric(&format!("{details}||3||"), count.clone()).is_err());
        let repeated = "|item|a|b|\n|---|---|---|\n|x|1|1|\n|y|2|2|\n||3|3|";
        assert!(numeric(repeated, count).is_err());
    }


    #[test]
    fn decimal_measures_keep_errors_and_missing_separate() {
        let metrics = json!([{"op":"sum","column":"n"},{"op":"avg","column":"n"},{"op":"min","column":"n","kind":"number"},{"op":"max","column":"date","kind":"date"}]);
        let result = numeric(DATA, metrics.clone()).unwrap();
        let results = &result.data["all"]["measures"];
        assert_eq!(results[0]["value"], "12.5");
        assert_eq!(results[1]["value"], "3.125");
        assert_eq!(results[1]["valid"], 4);
        assert_eq!(results[1]["missing"], 1);
        assert_eq!(results[2]["value"], "-2.5");
        assert_eq!(results[3]["value"], "2026-01-05");
        assert_eq!(result.rows, vec![2, 4]);
        assert_eq!(result.locations[0]["source_index"], 1);
        let broken = numeric(&DATA.replace("10.0", "10 EUR"), metrics).unwrap();
        let v = &broken.data["all"]["measures"];
        assert_eq!(v[0]["invalid"], 1);
        assert!(v[1]["value"].is_null() && v[2]["value"].is_null());
        assert_eq!(v[3]["value"], "2026-01-05");
    }

    #[test]
    fn exact_zero_empty_invalid_dates_and_verified_totals() {
        let sum = json!([{"op":"sum","column":"n"}]);
        let data = "|id|n|\n|---|---|\n|X|0.1|\n|Y|0.2|\n|Z|-0.3|\n";
        let report = numeric(&format!("{data}|合计|0|"), sum.clone()).unwrap();
        assert_eq!(report.data["scanned"], 3);
        assert_eq!(report.data["all"]["measures"][0]["value"], "0");
        assert!(numeric(&format!("{data}|合计|1|"), sum.clone()).is_err());
        assert!(numeric(&format!("{data}|小计|0|"), sum.clone()).is_err());
        let empty = numeric("|id|n|\n|---|---|\n|X||\n", sum).unwrap();
        assert!(empty.data["all"]["measures"][0]["value"].is_null());
        let date = numeric(
            &DATA.replace("2026-01-01", "03/04/05"),
            json!([{"op":"min","column":"date","kind":"date"}]),
        )
        .unwrap();
        assert_eq!(date.data["all"]["measures"][0]["invalid"], 1);
        assert!(date.rows.is_empty());
    }

    #[test]
    fn ties_are_counted_after_the_display_limit() {
        let mut data = "|id|n|\n|---|---|\n".to_owned();
        for i in 1..=2000 {
            data.push_str(&format!("|{i}|50|\n"))
        }
        let metrics = json!([{"op":"max","column":"n","kind":"number"}]);
        let report = numeric(&data, metrics.clone()).unwrap();
        let v = &report.data["all"]["measures"][0];
        assert_eq!(v["ties"], 2000);
        assert_eq!(v["shown"], 8);
        assert_eq!(v["truncated"], true);
        data.push_str("|new|51|\n");
        let report = numeric(&data, metrics).unwrap();
        assert_eq!(report.rows, vec![2000]);
        assert_eq!(report.data["all"]["measures"][0]["value"], "51");
    }

    fn stats(source: &str, extra: Value) -> Result<Value> {
        let tables = super::super::parse(source, Path::new("test.xlsx.md"));
        let mut raw = json!({"expected_version":"current","metrics":[{"op":"count"}]});
        for (k, v) in extra.as_object().unwrap() {
            raw[k] = v.clone();
        }
        let request: Aggregate = serde_json::from_value(raw)?;
        Ok(request.run(source, &tables[0], &|| Ok(()))?.data)
    }

    #[test]
    fn totals_need_structure_and_verification_but_notes_are_data() {
        let metrics = json!([{"op":"sum","column":"数量"},{"op":"avg","column":"数量"}]);
        let base = "|序号|货品|数量|\n|---|---|---|\n|1|甲|10|\n|2|乙|20|\n";
        let total = format!("{base}|3|合计|30|");
        let report = numeric(&total, metrics.clone()).unwrap();
        assert_eq!(report.data["scanned"], 2);
        assert_eq!(report.data["confirmed_total_excluded"], true);
        assert_eq!(report.data["all"]["measures"][0]["value"], "30");
        assert_eq!(report.data["all"]["measures"][1]["value"], "15");
        for suffix in [
            "|3|合计|31|",
            "|3|小计|30|",
            "|3|合计|30|\n|4|丙|20|",
            "|X|TOTAL|30|",
        ] {
            assert!(numeric(&format!("{base}{suffix}"), metrics.clone()).is_err());
        }
        let note = "|备注|货品|数量|\n|---|---|---|\n|合计|甲|11|\n|复核|乙|21|";
        let r = numeric(note, metrics).unwrap();
        assert_eq!(r.data["all"]["measures"][0]["value"], "32");
        assert_eq!(r.data["scanned"], 2);
        assert!(stats(
            &total,
            json!({"filters":[{"column":"货品","op":"eq","value":"甲"}]})
        )
        .is_err());
    }

    #[test]
    fn incompatible_units_invalidate_only_affected_statistics() {
        let src = "|id|uom|n|date|\n|---|---|---|---|\n|A|kg|10|2025-01-01|\n|B|L|20|2025-01-02|\n|C|kg|2|2025-01-03|\n";
        let metrics = json!([{"op":"sum","column":"n"},{"op":"avg","column":"n"},{"op":"max","column":"n","kind":"number"},{"op":"min","column":"date","kind":"date"}]);
        let v = stats(src, json!({"metrics":metrics,"group_by":"uom"})).unwrap();
        assert_eq!(v["all"]["rows"], 3);
        for i in 0..3 {
            assert!(v["all"]["measures"][i]["value"].is_null());
            assert!(v["all"]["measures"][i]["unavailable"].is_string());
        }
        assert_eq!(v["all"]["measures"][3]["value"], "2025-01-01");
        let kg = &v["groups"][1]["statistics"]["measures"];
        assert_eq!(kg[0]["unit"], "kg");
        assert_eq!(kg[0]["value"], "12");
        assert_eq!(kg[1]["value"], "6");
        assert_eq!(kg[2]["value"], "10");
        let v = stats(&src.replace("|L|", "||"), json!({"metrics":metrics})).unwrap();
        assert!(v["all"]["measures"][0]["value"].is_null());
        let custom = src.replace("uom", "scale");
        let v = stats(
            &custom,
            json!({"metrics":[{"op":"sum","column":"n","unit_column":"scale"}]}),
        )
        .unwrap();
        assert!(v["all"]["measures"][0]["value"].is_null());
        let range = json!({"op":"gt","column":"n","kind":"number","value":"1"});
        assert!(stats(src, json!({"filters":[range]})).is_err());
        let v = stats(
            src,
            json!({"filters":[range,{"op":"eq","column":"uom","value":"kg"}],"metrics":metrics}),
        )
        .unwrap();
        assert_eq!(v["all"]["measures"][0]["value"], "12");
    }

    #[test]
    fn match_display_text_once_preserving_literal_backslashes() {
        let src =
            "|x\\|y|id|\n|---|---|\n|A\\|B|1|\n|A\\\\\\|B|2|\n|A<br>B|3|\n|A\\<br>B|4|\n|A\\|B|5|";
        for (value, n) in [("A|B", 2), ("A\\|B", 1), ("A\nB", 1), ("A<br>B", 1)] {
            let v = stats(
                src,
                json!({"filters":[{"op":"eq","column":"x|y","value":value}]}),
            )
            .unwrap();
            assert_eq!(v["all"]["rows"], n, "{value}");
        }
        let v = stats(
            src,
            json!({"filters":[{"op":"prefix","column":"x|y","value":"A|"}],"group_by":"x|y"}),
        )
        .unwrap();
        assert_eq!(v["groups"][0]["value"], "A|B");
        let v = stats(
            src,
            json!({"metrics":[{"op":"count_distinct","column":"x|y","scope":"all"}]}),
        )
        .unwrap();
        assert_eq!(v["all"]["distinct"][0]["count"], 4);
    }

    #[test]
    fn derived_first_column_does_not_block_unrelated_measures() {
        let src = "|Category|n|\n|---|---|\n|X|10|\n||20|";
        let q = json!({"metrics":[{"op":"sum","column":"n"}]});
        let v = stats(src, q.clone()).unwrap();
        assert_eq!(v["all"]["measures"][0]["value"], "30");
        assert_eq!(v, stats(&src.replace("Category", "类别"), q).unwrap());
        assert!(stats(src, json!({"group_by":"Category"})).is_err());
    }
}
