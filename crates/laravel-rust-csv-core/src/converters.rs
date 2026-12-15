use crate::error::check;
use crate::record::Formatter;
use crate::{CsvError, LimitKind, Reader, Record, Result};
use std::fmt;

struct Output {
    text: String,
    limit: usize,
}

impl Output {
    fn new(reader: &Reader<'_>, limit: Option<usize>) -> Self {
        Self {
            text: String::new(),
            limit: limit.unwrap_or(reader.bounds().max_output_bytes),
        }
    }

    fn push_str(&mut self, text: &str) -> Result<()> {
        check(
            LimitKind::OutputBytes,
            self.limit,
            self.text.len().saturating_add(text.len()),
        )?;
        self.text.push_str(text);
        Ok(())
    }

    fn push(&mut self, ch: char) -> Result<()> {
        self.push_str(ch.encode_utf8(&mut [0; 4]))
    }

    fn formatted(&mut self, args: fmt::Arguments<'_>) -> Result<()> {
        fmt::write(self, args).map_err(|_| CsvError::LimitExceeded {
            kind: LimitKind::OutputBytes,
            limit: self.limit,
        })
    }
}

impl fmt::Write for Output {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push_str(text).map_err(|_| fmt::Error)
    }
}

/// HTML table rendering equivalent to PHP's `HTMLConverter`.
pub struct HtmlConverter {
    class: String,
    id: String,
    row_attr: Option<String>,
    column_attr: Option<String>,
    formatter: Option<Formatter>,
    max_output_bytes: Option<usize>,
}

impl Default for HtmlConverter {
    fn default() -> Self {
        Self {
            class: "table-csv-data".to_owned(),
            id: String::new(),
            row_attr: None,
            column_attr: None,
            formatter: None,
            max_output_bytes: None,
        }
    }
}

impl HtmlConverter {
    /// Creates PHP's default `HTMLConverter`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets table class and ID like PHP's `HTMLConverter::table`.
    pub fn table(mut self, class: impl Into<String>, id: impl Into<String>) -> Self {
        self.class = class.into();
        self.id = id.into();
        self
    }

    /// Sets the safe attribute for row offsets like PHP's `HTMLConverter::tr`.
    pub fn tr(mut self, attribute: &str) -> Result<Self> {
        self.row_attr = html_name(attribute)?;
        Ok(self)
    }

    /// Sets the safe attribute for column keys like PHP's `HTMLConverter::td`.
    pub fn td(mut self, attribute: &str) -> Result<Self> {
        self.column_attr = html_name(attribute)?;
        Ok(self)
    }

    /// Overrides the reader's output byte limit for PHP's `HTMLConverter` equivalent.
    pub fn max_output_bytes(mut self, maximum: usize) -> Self {
        self.max_output_bytes = Some(maximum);
        self
    }

    /// Sets a row transform like PHP's `HTMLConverter::formatter`.
    pub fn formatter(
        mut self,
        formatter: impl Fn(Vec<Option<String>>) -> Vec<Option<String>> + Send + Sync + 'static,
    ) -> Self {
        self.formatter = Some(Box::new(formatter));
        self
    }

    /// Conditionally changes configuration like PHP's `HTMLConverter::when`.
    pub fn when(self, enabled: bool, configure: impl FnOnce(Self) -> Self) -> Self {
        if enabled { configure(self) } else { self }
    }

    /// Writes escaped HTML like PHP's `HTMLConverter::convert`.
    pub fn convert(&self, reader: &Reader<'_>, header: &[String], footer: &[String]) -> Result<String> {
        let mut html = Output::new(reader, self.max_output_bytes);
        html.push_str("<table")?;
        if !self.class.is_empty() {
            attribute(&mut html, "class", &self.class, Markup::Html)?;
        }
        if !self.id.is_empty() {
            attribute(&mut html, "id", &self.id, Markup::Html)?;
        }
        html.push('>')?;
        html_section(&mut html, "thead", header)?;
        html_section(&mut html, "tfoot", footer)?;
        let has_sections = !header.is_empty() || !footer.is_empty();
        if has_sections {
            html.push_str("<tbody>")?;
        }
        for row in reader.records()? {
            let row = row?;
            html.push_str("<tr")?;
            if let Some(name) = &self.row_attr {
                attribute(&mut html, name, &row.offset().to_string(), Markup::Html)?;
            }
            html.push('>')?;
            let formatted = self
                .formatter
                .as_ref()
                .map(|format| format(row.as_slice().to_vec()));
            for (index, cell) in formatted.as_deref().unwrap_or(row.as_slice()).iter().enumerate() {
                html.push_str("<td")?;
                if let Some(name) = &self.column_attr {
                    let key = column_key(&row, index);
                    attribute(&mut html, name, &key, Markup::Html)?;
                }
                html.push('>')?;
                escaped(&mut html, cell.as_deref().unwrap_or_default(), Markup::Html)?;
                html.push_str("</td>")?;
            }
            html.push_str("</tr>")?;
        }
        if has_sections {
            html.push_str("</tbody>")?;
        }
        html.push_str("</table>")?;
        Ok(html.text)
    }
}

fn html_section(out: &mut Output, tag: &str, cells: &[String]) -> Result<()> {
    if cells.is_empty() {
        return Ok(());
    }
    out.formatted(format_args!("<{tag}><tr>"))?;
    for cell in cells {
        out.push_str("<th scope=\"col\">")?;
        escaped(out, cell, Markup::Html)?;
        out.push_str("</th>")?;
    }
    out.formatted(format_args!("</tr></{tag}>"))
}

fn html_name(name: &str) -> Result<Option<String>> {
    if name.is_empty() {
        return Ok(None);
    }
    let lower = name.to_ascii_lowercase();
    // Event attributes and URL-bearing attributes can interpret values as code.
    let inert = lower.starts_with("data-")
        || lower.starts_with("aria-")
        || matches!(lower.as_str(), "id" | "class" | "title" | "name" | "role");
    if !inert
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(CsvError::Markup);
    }
    Ok(Some(name.to_owned()))
}

#[derive(Clone, Copy)]
enum Markup {
    Html,
    XmlText,
    XmlAttribute,
}

fn escaped(output: &mut Output, text: &str, mode: Markup) -> Result<()> {
    for ch in text.chars() {
        match (ch, mode) {
            ('&', _) => output.push_str("&amp;"),
            ('<', _) => output.push_str("&lt;"),
            ('>', _) => output.push_str("&gt;"),
            ('"', Markup::Html | Markup::XmlAttribute) => output.push_str("&quot;"),
            ('\'', Markup::Html) => output.push_str("&#039;"),
            ('\'', Markup::XmlAttribute) => output.push_str("&apos;"),
            ('\r', Markup::XmlText | Markup::XmlAttribute) => output.push_str("&#13;"),
            ('\n', Markup::XmlAttribute) => output.push_str("&#10;"),
            ('\t', Markup::XmlAttribute) => output.push_str("&#9;"),
            _ => output.push(ch),
        }?;
    }
    Ok(())
}

fn attribute(output: &mut Output, name: &str, value: &str, mode: Markup) -> Result<()> {
    output.formatted(format_args!(" {name}=\""))?;
    escaped(output, value, mode)?;
    output.push('"')
}

fn column_key(row: &Record, index: usize) -> std::borrow::Cow<'_, str> {
    row.keys()
        .get(index)
        .map_or_else(|| index.to_string().into(), |key| key.as_str().into())
}

/// Layouts equivalent to PHP's `JsonFormat`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsonFormat {
    /// PHP `JsonFormat::Standard`, a single array.
    #[default]
    Standard,
    /// PHP `JsonFormat::NdJson`, one record per line.
    NdJson,
    /// PHP `JsonFormat::NdJsonHeader`, positional records following a header line.
    NdJsonHeader,
    /// PHP `JsonFormat::NdJsonHeaderLess`, positional records without a header.
    NdJsonHeaderLess,
}

/// JSON rendering equivalent to PHP's `JsonConverter`.
#[derive(Default)]
pub struct JsonConverter {
    format: JsonFormat,
    indent: Option<usize>,
    unescaped_slashes: bool,
    unescaped_unicode: bool,
    formatter: Option<Formatter>,
    max_output_bytes: Option<usize>,
}

impl JsonConverter {
    /// Creates PHP's default `JsonConverter`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Selects the layout like PHP's `JsonConverter::format`.
    pub fn format(mut self, format: JsonFormat) -> Self {
        self.format = format;
        self
    }

    /// Configures indentation like PHP's `JsonConverter::withPrettyPrint`.
    pub fn with_pretty_print(mut self, indent: usize) -> Result<Self> {
        if indent > 256 {
            return Err(CsvError::InvalidArgument("CSV JSON indentation is too large"));
        }
        self.indent = Some(indent);
        Ok(self)
    }

    /// Preserves literal slashes like PHP's `JsonConverter::withUnescapedSlashes`.
    pub fn with_unescaped_slashes(mut self) -> Self {
        self.unescaped_slashes = true;
        self
    }

    /// Preserves literal Unicode like PHP's `JsonConverter::withUnescapedUnicode`.
    pub fn with_unescaped_unicode(mut self) -> Self {
        self.unescaped_unicode = true;
        self
    }

    /// Overrides the reader's output byte limit for PHP's `JsonConverter` equivalent.
    pub fn max_output_bytes(mut self, maximum: usize) -> Self {
        self.max_output_bytes = Some(maximum);
        self
    }

    /// Sets a row transform like PHP's `JsonConverter::formatter`.
    pub fn formatter(
        mut self,
        formatter: impl Fn(Vec<Option<String>>) -> Vec<Option<String>> + Send + Sync + 'static,
    ) -> Self {
        self.formatter = Some(Box::new(formatter));
        self
    }

    /// Encodes the CSV table like PHP's `JsonConverter::encode`.
    pub fn encode(&self, reader: &Reader<'_>) -> Result<String> {
        let records = reader.records()?;
        let mut output = Output::new(reader, self.max_output_bytes);
        let standard = self.format == JsonFormat::Standard;
        let positional = matches!(
            self.format,
            JsonFormat::NdJsonHeader | JsonFormat::NdJsonHeaderLess
        );
        if self.format == JsonFormat::NdJsonHeader {
            if records.header().is_empty() {
                return Err(CsvError::InvalidArgument(
                    "A non empty header must be provided when using `JsonFormat::NdJsonHeader`.",
                ));
            }
            output.push('[')?;
            for (index, key) in records.header().iter().enumerate() {
                if index != 0 {
                    output.push(',')?;
                }
                self.string(&mut output, key)?;
            }
            output.push_str("]\n")?;
        }

        if standard {
            output.push('[')?;
        }
        let mut any = false;
        for row in records {
            let row = row?;
            if standard {
                self.item(&mut output, any, 1)?;
            }
            let formatted = self
                .formatter
                .as_ref()
                .map(|format| format(row.as_slice().to_vec()));
            let cells = formatted.as_deref().unwrap_or(row.as_slice());
            let array = positional
                || row
                    .keys()
                    .iter()
                    .enumerate()
                    .all(|(index, key)| index.to_string() == *key);
            output.push(if array { '[' } else { '{' })?;
            for (index, cell) in cells.iter().enumerate() {
                self.item(&mut output, index != 0, 2)?;
                if !array {
                    self.string(&mut output, &column_key(&row, index))?;
                    output.push_str(if standard && self.indent.is_some() {
                        ": "
                    } else {
                        ":"
                    })?;
                }
                match cell {
                    Some(value) => self.string(&mut output, value)?,
                    None => output.push_str("null")?,
                }
            }
            if !cells.is_empty() {
                self.indent(&mut output, 1)?;
            }
            output.push(if array { ']' } else { '}' })?;
            if !standard {
                output.push('\n')?;
            }
            any = true;
        }
        if standard {
            if any {
                self.indent(&mut output, 0)?;
            }
            output.push(']')?;
        }
        Ok(output.text)
    }

    /// Saves bounded output like PHP's `JsonConverter::save`, returning the bytes written.
    ///
    /// For example, `JsonConverter::new().save(&Reader::from_str("id\n1\n"), path)?`
    /// writes the array to `path`.
    pub fn save(&self, reader: &Reader<'_>, path: impl AsRef<std::path::Path>) -> Result<usize> {
        let output = self.encode(reader)?;
        std::fs::write(path, &output)?;
        Ok(output.len())
    }

    fn item(&self, output: &mut Output, comma: bool, level: usize) -> Result<()> {
        if comma {
            output.push(',')?;
        }
        self.indent(output, level)
    }

    fn indent(&self, output: &mut Output, level: usize) -> Result<()> {
        if let Some(indent) = self.indent.filter(|_| self.format == JsonFormat::Standard) {
            const SPACES: &[u8; 256] = &[b' '; 256];
            output.push('\n')?;
            for _ in 0..level {
                output.push_str(std::str::from_utf8(&SPACES[..indent]).map_err(|_| CsvError::Encoding)?)?;
            }
        }
        Ok(())
    }

    fn string(&self, output: &mut Output, value: &str) -> Result<()> {
        output.push('"')?;
        for ch in value.chars() {
            match ch {
                '"' => output.push_str("\\\"")?,
                '\\' => output.push_str("\\\\")?,
                '/' if !self.unescaped_slashes => output.push_str("\\/")?,
                '\n' => output.push_str("\\n")?,
                '\r' => output.push_str("\\r")?,
                '\t' => output.push_str("\\t")?,
                '\x08' => output.push_str("\\b")?,
                '\x0c' => output.push_str("\\f")?,
                '\0'..='\x1f' => output.formatted(format_args!("\\u{:04x}", ch as u32))?,
                ch if !ch.is_ascii()
                    && (!self.unescaped_unicode
                        || !self.unescaped_slashes && matches!(ch, '\u{2028}' | '\u{2029}')) =>
                {
                    for &mut unit in ch.encode_utf16(&mut [0; 2]) {
                        output.formatted(format_args!("\\u{unit:04x}"))?;
                    }
                }
                _ => output.push(ch)?,
            }
        }
        output.push('"')
    }
}

/// XML rendering equivalent to PHP's `XMLConverter`.
pub struct XmlConverter {
    root: String,
    record: String,
    field: Option<String>,
    row_attr: Option<String>,
    column_attr: Option<String>,
    formatter: Option<Formatter>,
    max_output_bytes: Option<usize>,
}

impl Default for XmlConverter {
    fn default() -> Self {
        Self {
            root: "csv".to_owned(),
            record: "row".to_owned(),
            field: Some("cell".to_owned()),
            row_attr: None,
            column_attr: None,
            formatter: None,
            max_output_bytes: None,
        }
    }
}

impl XmlConverter {
    /// Creates PHP's default `XMLConverter`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks usable XML names like PHP's `XMLConverter::supportsHeader`.
    pub fn supports_header(header: &[String]) -> bool {
        !header.is_empty() && header.iter().all(|key| xml_name(key))
    }

    /// Configures the root like PHP's `XMLConverter::rootElement`.
    pub fn root_element(mut self, name: &str) -> Result<Self> {
        self.root = required_name(name)?;
        Ok(self)
    }

    /// Configures each row like PHP's `XMLConverter::recordElement`.
    pub fn record_element(mut self, name: &str, offset_attr: &str) -> Result<Self> {
        self.record = required_name(name)?;
        self.row_attr = optional_name(offset_attr)?;
        Ok(self)
    }

    /// Configures each cell like PHP's `XMLConverter::fieldElement`. `None` uses column names.
    pub fn field_element(mut self, name: Option<&str>, column_attr: &str) -> Result<Self> {
        self.field = name.map(required_name).transpose()?;
        self.column_attr = optional_name(column_attr)?;
        Ok(self)
    }

    /// Overrides the reader's output byte limit for PHP's `XMLConverter` equivalent.
    pub fn max_output_bytes(mut self, maximum: usize) -> Self {
        self.max_output_bytes = Some(maximum);
        self
    }

    /// Sets a row transform like PHP's `XMLConverter::formatter`.
    pub fn formatter(
        mut self,
        formatter: impl Fn(Vec<Option<String>>) -> Vec<Option<String>> + Send + Sync + 'static,
    ) -> Self {
        self.formatter = Some(Box::new(formatter));
        self
    }

    /// Renders the XML root and its contents like PHP's `XMLConverter::import`.
    pub fn import(&self, reader: &Reader<'_>) -> Result<String> {
        let mut xml = Output::new(reader, self.max_output_bytes);
        xml.formatted(format_args!("<{}", self.root))?;
        let mut records = reader.records()?.peekable();
        if records.peek().is_none() {
            xml.push_str("/>")?;
            return Ok(xml.text);
        }
        xml.push('>')?;
        for row in records {
            let row = row?;
            xml.formatted(format_args!("<{}", self.record))?;
            if let Some(name) = &self.row_attr {
                attribute(&mut xml, name, &row.offset().to_string(), Markup::XmlAttribute)?;
            }
            let formatted = self
                .formatter
                .as_ref()
                .map(|format| format(row.as_slice().to_vec()));
            let cells = formatted.as_deref().unwrap_or(row.as_slice());
            if cells.is_empty() {
                xml.push_str("/>")?;
                continue;
            }
            xml.push('>')?;
            for (index, cell) in cells.iter().enumerate() {
                let key = column_key(&row, index);
                let tag = self.field.as_deref().unwrap_or(&key);
                let text = cell.as_deref().unwrap_or_default();
                if !xml_name(tag) || !xml_value(text) || !xml_value(&key) {
                    return Err(CsvError::Markup);
                }
                xml.formatted(format_args!("<{tag}"))?;
                if let Some(name) = &self.column_attr {
                    attribute(&mut xml, name, &key, Markup::XmlAttribute)?;
                }
                xml.push('>')?;
                escaped(&mut xml, text, Markup::XmlText)?;
                xml.formatted(format_args!("</{tag}>"))?;
            }
            xml.formatted(format_args!("</{}>", self.record))?;
        }
        xml.formatted(format_args!("</{}>", self.root))?;
        Ok(xml.text)
    }
}

fn optional_name(name: &str) -> Result<Option<String>> {
    if name.is_empty() {
        Ok(None)
    } else if name == "xmlns" {
        Err(CsvError::Markup)
    } else {
        required_name(name).map(Some)
    }
}

fn required_name(name: &str) -> Result<String> {
    if xml_name(name) {
        Ok(name.to_owned())
    } else {
        Err(CsvError::Markup)
    }
}

fn xml_name(name: &str) -> bool {
    fn start(ch: char) -> bool {
        matches!(ch, 'A'..='Z' | 'a'..='z' | '_' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' |
            '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' |
            '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' |
            '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
    }
    let mut chars = name.chars();
    // Namespace prefixes require bindings. This serializer emits unqualified names.
    chars.next().is_some_and(start) && chars.all(|ch| start(ch) ||
        matches!(ch, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}'))
}

fn xml_value(value: &str) -> bool {
    value.chars().all(|ch| matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}'))
}
