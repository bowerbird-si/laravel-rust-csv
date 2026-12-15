use crate::error::check;
use crate::{ColumnRef, CsvError, LimitKind, Reader, Result, ResultSet};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// RFC 7111 tabular selections equivalent to PHP's `FragmentFinder`.
#[derive(Debug, Default, Clone, Copy)]
pub struct FragmentFinder;

impl FragmentFinder {
    /// Returns all selected fragments like PHP's `FragmentFinder::findAll`.
    pub fn find_all(&self, expression: &str, reader: &Reader<'_>) -> Result<Vec<ResultSet>> {
        self.find(expression, reader, false, false)
    }

    /// Returns the first matching result like PHP's `FragmentFinder::findFirst`.
    pub fn find_first(&self, expression: &str, reader: &Reader<'_>) -> Result<Option<ResultSet>> {
        Ok(self
            .find(expression, reader, false, true)?
            .into_iter()
            .next()
            .filter(has_first_record))
    }

    /// Requires a valid matching selection like PHP's `FragmentFinder::findFirstOrFail`.
    pub fn find_first_or_fail(&self, expression: &str, reader: &Reader<'_>) -> Result<ResultSet> {
        self.find(expression, reader, true, true)?
            .into_iter()
            .next()
            .filter(has_first_record)
            .ok_or(CsvError::FragmentNotFound)
    }

    fn find(
        &self,
        expression: &str,
        reader: &Reader<'_>,
        required: bool,
        first_only: bool,
    ) -> Result<Vec<ResultSet>> {
        let limits = reader.bounds();
        check(LimitKind::InputBytes, limits.max_input_bytes, expression.len())?;
        let Some((kind, raw)) = expression.split_once('=').filter(|(kind, _)| {
            ["row", "col", "cell"]
                .iter()
                .any(|token| kind.eq_ignore_ascii_case(token))
        }) else {
            return if required {
                Err(CsvError::FragmentNotFound)
            } else {
                Ok(vec![ResultSet::default()])
            };
        };
        let table = reader.result_set()?;
        let width = if table.header().is_empty() {
            table.records().first().map_or(0, |row| row.as_slice().len())
        } else {
            table.header().len()
        };

        let mut invalid = false;
        let mut selections = Vec::new();
        for (index, piece) in raw.split(';').enumerate() {
            check(LimitKind::Records, limits.max_records, index + 1)?;
            let item = if kind.eq_ignore_ascii_case("row") {
                range(piece).map(|rows| (rows, None))
            } else if kind.eq_ignore_ascii_case("col") {
                range(piece)
                    .filter(|cols| *cols.start() < width)
                    .map(|cols| (0..=usize::MAX, Some(cols)))
            } else {
                cell(piece)
                    .filter(|(_, cols)| *cols.start() < width)
                    .map(|(rows, cols)| (rows, Some(cols)))
            };
            match item {
                Some(selection) => selections.push(selection),
                None => invalid = true,
            }
        }
        if required && invalid {
            return Err(CsvError::FragmentNotFound);
        }
        if selections.is_empty() {
            return Ok(vec![ResultSet::default()]);
        }

        if kind.eq_ignore_ascii_case("row") {
            let mut selected: Vec<_> = selections.into_iter().map(|(rows, _)| rows).collect();
            selected.sort_unstable_by_key(|range| *range.start());
            let mut combined: Vec<RangeInclusive<usize>> = Vec::new();
            for range in selected {
                match combined.last_mut() {
                    Some(previous) if *range.start() <= previous.end().saturating_add(1) => {
                        *previous = *previous.start()..=*previous.end().max(range.end());
                    }
                    _ => combined.push(range),
                }
            }
            let header = table.header().to_vec();
            let rows = table
                .into_records()
                .into_iter()
                .filter(|row| {
                    let index = combined.partition_point(|range| *range.end() < row.offset());
                    combined
                        .get(index)
                        .is_some_and(|range| range.contains(&row.offset()))
                })
                .collect();
            return Ok(vec![ResultSet::new(header, rows)]);
        }
        if kind.eq_ignore_ascii_case("col") {
            let mut remaining: BTreeSet<_> = (0..width).collect();
            let mut columns = Vec::new();
            for (_, range) in selections {
                if let Some(range) = range {
                    while let Some(&index) = remaining.range(range.clone()).next() {
                        remaining.remove(&index);
                        columns.push(ColumnRef::Index(index as isize));
                    }
                }
                if remaining.is_empty() {
                    break;
                }
            }
            return Ok(vec![table.select(&columns)?]);
        }

        let mut results = Vec::new();
        let mut bytes = 0usize;
        let mut count = 0usize;
        for (rows, cols) in selections {
            let Some(cols) = cols else { continue };
            let columns: Vec<_> = (*cols.start()..=(*cols.end()).min(width.saturating_sub(1)))
                .map(|column| ColumnRef::Index(column as isize))
                .collect();
            let end = (*rows.end()).min(table.len().saturating_sub(1));
            let part = table.records().get(*rows.start()..=end).unwrap_or_default();
            count = count.saturating_add(part.len().max(1));
            check(LimitKind::Records, limits.max_records, count)?;
            // Repeated cell ranges can copy headers and rows into separate tables.
            for name in table.header() {
                bytes = bytes
                    .saturating_add(name.len())
                    .saturating_add(std::mem::size_of::<String>());
                check(LimitKind::InputBytes, limits.max_input_bytes, bytes)?;
            }
            for row in part {
                let row_bytes = row.as_slice().iter().flatten().map(String::len).sum::<usize>();
                bytes = bytes.saturating_add(row_bytes).saturating_add(
                    row.as_slice()
                        .len()
                        .saturating_mul(std::mem::size_of::<Option<String>>()),
                );
                check(LimitKind::InputBytes, limits.max_input_bytes, bytes)?;
            }
            results.push(ResultSet::new(table.header().to_vec(), part.to_vec()).select(&columns)?);
            if first_only {
                break;
            }
        }
        Ok(results)
    }
}

fn has_first_record(result: &ResultSet) -> bool {
    result
        .records()
        .first()
        .is_some_and(|row| !row.as_slice().is_empty())
}

fn position(s: &str) -> Option<usize> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<usize>().ok()?.checked_sub(1)
}

fn range(s: &str) -> Option<RangeInclusive<usize>> {
    let (start, end) = s
        .split_once('-')
        .map_or((s, None), |(start, end)| (start, Some(end)));
    let start = position(start)?;
    let end = match end {
        Some("*") => usize::MAX,
        Some(end) => position(end)?,
        None => start,
    };
    (end >= start).then_some(start..=end)
}

fn coordinate(s: &str) -> Option<(usize, usize)> {
    let (row, col) = s.split_once(',')?;
    Some((position(row)?, position(col)?))
}

fn cell(s: &str) -> Option<(RangeInclusive<usize>, RangeInclusive<usize>)> {
    let (start, end) = s
        .split_once('-')
        .map_or((s, None), |(start, end)| (start, Some(end)));
    let (row, col) = coordinate(start)?;
    let (end_row, end_col) = match end {
        Some("*") => (usize::MAX, usize::MAX),
        Some(end) => coordinate(end)?,
        None => (row, col),
    };
    (end_row >= row && end_col >= col).then_some((row..=end_row, col..=end_col))
}
