use super::{cells, Table};

/// Count only complete, visible Markdown rows from a single authorized spreadsheet table.
pub(crate) fn count_groups(
    source: &str,
    table: &Table,
    field: &str,
    distinct: Option<&str>,
    cancel: &tokio_util::sync::CancellationToken,
) -> anyhow::Result<serde_json::Value> {
    use anyhow::ensure;
    use std::collections::{BTreeMap, HashSet};
    ensure!(table.html.is_none(), "仅支持电子表格转换的 Markdown 表格");
    let header = source[table.start..].lines().next().unwrap_or_default();
    ensure!(
        field.len() <= 512 && distinct.is_none_or(|x| x.len() <= 512),
        "统计列名过长"
    );
    let labels: Vec<_> = cells(header).map(str::trim).collect();
    let column = |label: &str| -> anyhow::Result<usize> {
        let mut indexes = labels
            .iter()
            .enumerate()
            .filter(|(_, s)| **s == label.trim());
        let index = indexes.next().map(|(n, _)| n);
        ensure!(
            !label.trim().is_empty() && indexes.next().is_none(),
            "统计列不存在或不唯一，请先读取表头"
        );
        index.ok_or_else(|| anyhow::anyhow!("统计列不存在，请先读取表头"))
    };
    let value = column(field)?;
    let key = distinct.map(column).transpose()?;
    // Like a labeled total, a reconciled numeric footer is not a category.
    // This legacy operation rejects summaries instead of changing its denominator.
    ensure!(
        !super::aggregate::reconciled_footer(source, table, &labels, &|| {
            ensure!(!cancel.is_cancelled(), "已停止");
            Ok(())
        })?,
        "末行含汇总，请改用 aggregate 核对明细范围"
    );
    let mut counts = BTreeMap::new();
    let mut keys = HashSet::new();
    let mut raw = BTreeMap::new();
    let mut blank = 0usize;
    let mut duplicate = 0usize;
    for row in &table.rows {
        ensure!(!cancel.is_cancelled(), "已停止");
        let fields: Vec<_> = cells(&source[row.clone()]).map(str::trim).collect();
        ensure!(fields.len() == labels.len(), "行列不齐，不能确定统计口径");
        ensure!(
            !fields
                .iter()
                .any(|s| matches!(*s, "合计" | "小计" | "总计" | "汇总" | "Total" | "TOTAL")),
            "含汇总行，请先核对范围"
        );
        let group = fields[value];
        if group.is_empty() {
            blank += 1;
            continue;
        }
        ensure!(
            group.chars().count() <= 64 && group != labels[value],
            "类别过长或重复表头"
        );
        *raw.entry(group).or_insert(0usize) += 1;
        if let Some(index) = key {
            ensure!(!fields[index].is_empty(), "去重列有空值");
            if !keys.insert((group, fields[index])) {
                duplicate += 1;
                continue;
            }
        }
        *counts.entry(group).or_insert(0usize) += 1;
        ensure!(counts.len() <= 32, super::aggregate::GROUP_LIMIT);
    }
    ensure!(!counts.is_empty(), "没有可统计的分类");
    let groups = counts
        .into_iter()
        .map(|(value, count)| serde_json::json!({"value":value,"rows":raw[value],"count":count}))
        .collect::<Vec<_>>();
    Ok(
        serde_json::json!({"group_by":field,"distinct_by":distinct,"groups":groups,
        "visible_rows":table.rows.len(),"blank_rows":blank,"duplicate_rows":duplicate,
        "counted":table.rows.len()-blank-duplicate}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use tokio_util::sync::CancellationToken;
    fn count(body: &str, key: Option<&str>) -> anyhow::Result<serde_json::Value> {
        let tables = super::super::parse(body, std::path::Path::new("test.md"));
        count_groups(body, &tables[0], "类别", key, &CancellationToken::new())
    }
    #[test]
    fn too_many_groups_returns_a_fixed_diagnostic_without_cell_values() {
        let mut body = String::from("|类别|编号|\n|---|---|\n");
        for i in 0..32 {
            body.push_str(&format!("|private-{i}|item-{i}|\n"));
        }
        assert_eq!(count(&body, None).unwrap()["counted"], 32);
        body.push_str("|private-extra|item-32|");
        let err = count(&body, None).unwrap_err();
        let problem = err.downcast_ref::<super::super::aggregate::Problem>().unwrap();
        assert_eq!(problem.0, super::super::aggregate::GROUP_LIMIT.0);
        assert!(!problem.0.contains("private"));
    }
    #[test]
    fn unlabeled_total_is_not_counted_as_an_extra_category() {
        let body = "|类别|编号|数量|运费|\n|---|---|---|---|\n|甲|01|2|1|\n|乙|02|3|1|\n|||5|2|";
        assert!(count(body, None).is_err());
        assert_eq!(count(&body.replace("5|2|", "8|9|"), None).unwrap()["blank_rows"], 1);
    }
    #[test]
    fn grouped_counts_preserve_both_denominators() {
        let body = "|类别|编号|\n|---|---|\n|甲|01|\n|乙|01|\n|甲|01|\n| |99|\n|甲|02|";
        let r = count(body, Some("编号")).unwrap();
        assert_eq!(r["visible_rows"], 5);
        assert_eq!(r["blank_rows"], 1);
        assert_eq!(r["duplicate_rows"], 1);
        assert_eq!(r["counted"], 3);
        assert_eq!(count(body, None).unwrap()["counted"], 4);
        let g = r["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["value"] == "甲")
            .unwrap();
        assert_eq!(g["rows"], 3);
        assert_eq!(g["count"], 2);
        assert!(!r.to_string().contains("01"));
    }
    #[test]
    fn grouped_counts_reject_ambiguous_columns_totals_and_missing_keys() {
        for body in [
            "|类别|类别|\n|---|---|\n|甲|乙|",
            "|类别|编号|\n|---|---|\n|甲|1|\n|合计|1|",
            "|类别|编号|\n|---|---|\n|甲| |",
        ] {
            assert!(count(body, Some("编号")).is_err());
        }
    }
}
