use crate::{CsvError, Result};

/// Spreadsheet cell formatter equivalent to PHP's `EscapeFormula`.
#[derive(Debug, Clone)]
pub struct EscapeFormula {
    escape: char,
    special: Vec<char>,
    strict: bool,
}

impl Default for EscapeFormula {
    fn default() -> Self {
        Self::new()
    }
}

impl EscapeFormula {
    /// Uses the PHP `EscapeFormula` defaults, including apostrophe doubling.
    pub fn new() -> Self {
        Self {
            escape: '\'',
            special: vec!['=', '-', '+', '@', '\t', '\r'],
            strict: false,
        }
    }

    /// Extends PHP's `EscapeFormula` to guard leading spreadsheet whitespace.
    pub fn strict() -> Self {
        let mut escaper = Self::new();
        escaper.strict = true;
        escaper.special.extend(['＝', '＋', '－', '＠']);
        escaper
    }

    /// Sets the prefix passed to the PHP `EscapeFormula` constructor.
    pub fn with_escape(mut self, escape: char) -> Result<Self> {
        if self.strict && (strict_leading_ignorable(escape) || self.special.contains(&escape)) {
            return Err(CsvError::InvalidArgument(
                "Strict formula escape must be a non-trigger character",
            ));
        }
        self.escape = escape;
        Ok(self)
    }

    /// Adds PHP's single-byte formula triggers, or single Unicode scalars in strict mode.
    pub fn with_special_chars(mut self, chars: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self> {
        for value in chars {
            let value = value.as_ref();
            let ch = if self.strict {
                let mut chars = value.chars();
                chars
                    .next()
                    .filter(|ch| chars.next().is_none() && *ch != self.escape)
            } else {
                match value.as_bytes() {
                    [byte] => Some(char::from(*byte)),
                    _ => None,
                }
            };
            let ch = ch.ok_or(CsvError::InvalidArgument(if self.strict {
                "Formula triggers must be single Unicode scalars distinct from a strict escape"
            } else {
                "Formula triggers must be single-byte characters distinct from a strict escape"
            }))?;
            if !self.special.contains(&ch) {
                self.special.push(ch);
            }
        }
        Ok(self)
    }

    /// Reports whether the PHP-compatible formatter uses extended spreadsheet protections.
    pub fn is_strict(&self) -> bool {
        self.strict
    }

    /// Returns the prefix like PHP's `EscapeFormula::getEscape`.
    pub fn escape_char(&self) -> char {
        self.escape
    }

    /// Returns the configured triggers like PHP's `EscapeFormula::getSpecialCharacters`.
    pub fn special_chars(&self) -> &[char] {
        &self.special
    }

    fn needs_escape(&self, cell: &str) -> bool {
        cell.starts_with(|ch| {
            self.special.contains(&ch) || self.strict && matches!(ch, '\n' | '\x0b' | '\x0c')
        }) || self.strict
            && cell
                .trim_start_matches(strict_leading_ignorable)
                .starts_with(|ch| self.special.contains(&ch))
    }

    /// Guards one cell as PHP's `EscapeFormula::escapeRecord` would.
    pub fn escape_cell(&self, cell: &str) -> String {
        if cell.starts_with(self.escape) || self.needs_escape(cell) {
            format!("{}{cell}", self.escape)
        } else {
            cell.to_owned()
        }
    }

    /// Reverses one guarded cell as PHP's `EscapeFormula::unescapeRecord` would.
    pub fn unescape_cell(&self, cell: &str) -> String {
        cell.strip_prefix(self.escape)
            .filter(|value| value.starts_with(self.escape) || self.needs_escape(value))
            .unwrap_or(cell)
            .to_owned()
    }

    /// Guards each present cell like PHP's `EscapeFormula::escapeRecord`.
    pub fn escape_record(&self, mut row: Vec<Option<String>>) -> Vec<Option<String>> {
        for cell in row.iter_mut().flatten() {
            if cell.starts_with(self.escape) || self.needs_escape(cell) {
                cell.insert(0, self.escape);
            }
        }
        row
    }

    /// Like PHP's `EscapeFormula::escapeRecord`, also guards a strict export's first `sep=` row.
    ///
    /// For example, a single field containing `sep=;` becomes `'sep=;` in strict mode.
    pub fn escape_first_record(&self, row: Vec<Option<String>>) -> Vec<Option<String>> {
        let mut row = self.escape_record(row);
        if self.strict
            && let [Some(cell)] = row.as_mut_slice()
            && is_separator_directive(cell)
        {
            cell.insert(0, self.escape);
        }
        row
    }

    /// Reverses [`EscapeFormula::escape_first_record`], including strict `sep=` directives.
    pub fn unescape_first_record(&self, mut row: Vec<Option<String>>) -> Vec<Option<String>> {
        if self.strict
            && let [Some(cell)] = row.as_mut_slice()
            && let Some(rest) = cell.strip_prefix(self.escape)
            && is_separator_directive(rest)
        {
            *cell = rest.to_owned();
            return row;
        }
        self.unescape_record(row)
    }

    /// Reverses guarding like PHP's `EscapeFormula::unescapeRecord`.
    pub fn unescape_record(&self, row: Vec<Option<String>>) -> Vec<Option<String>> {
        row.into_iter()
            .map(|cell| cell.map(|s| self.unescape_cell(&s)))
            .collect()
    }
}

fn is_separator_directive(cell: &str) -> bool {
    let text = cell.trim_start_matches(strict_leading_ignorable);
    let text = text
        .strip_prefix('"')
        .unwrap_or(text)
        .trim_start_matches(strict_leading_ignorable);
    text.as_bytes()
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"sep="))
}

fn strict_leading_ignorable(ch: char) -> bool {
    matches!(ch, '\u{feff}' | ' ' | '\t' | '\r' | '\n' | '\x0b' | '\x0c')
}
