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
        Self {
            strict: true,
            ..Self::new()
        }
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

    /// Adds the single-byte triggers accepted by PHP's `EscapeFormula` constructor.
    pub fn with_special_chars(mut self, chars: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self> {
        for value in chars {
            let [byte] = value.as_ref().as_bytes() else {
                return Err(CsvError::InvalidArgument(
                    "Formula triggers must be single-byte characters distinct from a strict escape",
                ));
            };
            let ch = char::from(*byte);
            if self.strict && ch == self.escape {
                return Err(CsvError::InvalidArgument(
                    "Formula triggers must be single-byte characters distinct from a strict escape",
                ));
            }
            if !self.special.contains(&ch) {
                self.special.push(ch);
            }
        }
        Ok(self)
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
    pub fn escape_record(&self, row: Vec<Option<String>>) -> Vec<Option<String>> {
        row.into_iter()
            .map(|cell| cell.map(|s| self.escape_cell(&s)))
            .collect()
    }

    /// Reverses guarding like PHP's `EscapeFormula::unescapeRecord`.
    pub fn unescape_record(&self, row: Vec<Option<String>>) -> Vec<Option<String>> {
        row.into_iter()
            .map(|cell| cell.map(|s| self.unescape_cell(&s)))
            .collect()
    }
}

fn strict_leading_ignorable(ch: char) -> bool {
    matches!(ch, '\u{feff}' | ' ' | '\t' | '\r' | '\n' | '\x0b' | '\x0c')
}
