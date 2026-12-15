use crate::record::Formatter;
use crate::{CsvError, Reader, Record, Result};
use serde::Serialize;
use serde::ser::{SerializeMap, Serializer as _};
use std::fmt::Write as _;

/// HTML table rendering equivalent to PHP's `HTMLConverter`.
pub struct HtmlConverter {
    class: String,
    id: String,
    row_attr: Option<String>,
    column_attr: Option<String>,
    formatter: Option<Formatter>,
}

impl Default for HtmlConverter {
    fn default() -> Self {
        Self {
            class: "table-csv-data".to_owned(),
            id: String::new(),
            row_attr: None,
            column_attr: None,
            formatter: None,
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
        let mut html = "<table".to_owned();
        if !self.class.is_empty() {
            attribute(&mut html, "class", &self.class, Markup::Html);
        }
        if !self.id.is_empty() {
            attribute(&mut html, "id", &self.id, Markup::Html);
        }
        html.push('>');
        html_section(&mut html, "thead", header);
        html_section(&mut html, "tfoot", footer);
        let has_sections = !header.is_empty() || !footer.is_empty();
        if has_sections {
            html.push_str("<tbody>");
        }
        for row in reader.records()? {
            let row = row?;
            html.push_str("<tr");
            if let Some(name) = &self.row_attr {
                attribute(&mut html, name, &row.offset().to_string(), Markup::Html);
            }
            html.push('>');
            let formatted = self
                .formatter
                .as_ref()
                .map(|format| format(row.as_slice().to_vec()));
            for (index, cell) in formatted.as_deref().unwrap_or(row.as_slice()).iter().enumerate() {
                html.push_str("<td");
                if let Some(name) = &self.column_attr {
                    let key = column_key(&row, index);
                    attribute(&mut html, name, &key, Markup::Html);
                }
                html.push('>');
                escaped(&mut html, cell.as_deref().unwrap_or_default(), Markup::Html);
                html.push_str("</td>");
            }
            html.push_str("</tr>");
        }
        if has_sections {
            html.push_str("</tbody>");
        }
        html.push_str("</table>");
        Ok(html)
    }
}

fn html_section(out: &mut String, tag: &str, cells: &[String]) {
    if cells.is_empty() {
        return;
    }
    let _ = write!(out, "<{tag}><tr>");
    for cell in cells {
        out.push_str("<th scope=\"col\">");
        escaped(out, cell, Markup::Html);
        out.push_str("</th>");
    }
    let _ = write!(out, "</tr></{tag}>");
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

fn escaped(output: &mut String, text: &str, mode: Markup) {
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
        }
    }
}

fn attribute(output: &mut String, name: &str, value: &str, mode: Markup) {
    let _ = write!(output, " {name}=\"");
    escaped(output, value, mode);
    output.push('"');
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
        let standard = self.format == JsonFormat::Standard;
        let positional = matches!(
            self.format,
            JsonFormat::NdJsonHeader | JsonFormat::NdJsonHeaderLess
        );
        let mut bytes = Vec::new();
        if self.format == JsonFormat::NdJsonHeader {
            if records.header().is_empty() {
                return Err(CsvError::InvalidArgument(
                    "A non empty header must be provided when using `JsonFormat::NdJsonHeader`.",
                ));
            }
            serde_json::to_writer(&mut bytes, records.header()).map_err(|_| CsvError::Encoding)?;
            bytes.push(b'\n');
        }

        if standard {
            // Serialize incrementally to keep object keys in CSV order.
            use serde::ser::SerializeSeq;
            let indent = vec![b' '; self.indent.unwrap_or_default()];
            if self.indent.is_some() {
                let formatter = serde_json::ser::PrettyFormatter::with_indent(&indent);
                let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
                let mut sequence = serializer.serialize_seq(None).map_err(|_| CsvError::Encoding)?;
                for row in records {
                    self.with_row(row?, |row| sequence.serialize_element(&JsonRow(row, false)))?;
                }
                SerializeSeq::end(sequence).map_err(|_| CsvError::Encoding)?;
            } else {
                let mut serializer = serde_json::Serializer::new(&mut bytes);
                let mut sequence = serializer.serialize_seq(None).map_err(|_| CsvError::Encoding)?;
                for row in records {
                    self.with_row(row?, |row| sequence.serialize_element(&JsonRow(row, false)))?;
                }
                SerializeSeq::end(sequence).map_err(|_| CsvError::Encoding)?;
            }
        } else {
            for row in records {
                self.with_row(row?, |row| {
                    serde_json::to_writer(&mut bytes, &JsonRow(row, positional))
                })?;
                bytes.push(b'\n');
            }
        }
        let json = String::from_utf8(bytes).map_err(|_| CsvError::Encoding)?;
        if self.unescaped_slashes && self.unescaped_unicode {
            return Ok(json);
        }
        let mut escaped = String::new();
        for ch in json.chars() {
            if ch == '/' && !self.unescaped_slashes {
                escaped.push_str("\\/");
            } else if !ch.is_ascii() && (!self.unescaped_unicode || matches!(ch, '\u{2028}' | '\u{2029}')) {
                for &mut unit in ch.encode_utf16(&mut [0; 2]) {
                    let _ = write!(escaped, "\\u{unit:04x}");
                }
            } else {
                escaped.push(ch);
            }
        }
        Ok(escaped)
    }

    fn with_row(&self, row: Record, serialize: impl FnOnce(&Record) -> serde_json::Result<()>) -> Result<()> {
        if let Some(format) = &self.formatter {
            use crate::record::Keys;
            let keys = Keys::from(row.keys());
            let formatted = Record::new(row.offset(), format(row.into_fields())).with_keys(keys);
            serialize(&formatted)
        } else {
            serialize(&row)
        }
        .map_err(|_| CsvError::Encoding)
    }
}

struct JsonRow<'a>(&'a Record, bool);

impl Serialize for JsonRow<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let row = self.0;
        if self.1
            || row
                .keys()
                .iter()
                .enumerate()
                .all(|(index, key)| index.to_string() == *key)
        {
            return row.as_slice().serialize(serializer);
        }
        let mut map = serializer.serialize_map(Some(row.as_slice().len()))?;
        for (index, value) in row.as_slice().iter().enumerate() {
            map.serialize_entry(column_key(row, index).as_ref(), value)?;
        }
        map.end()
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
        let mut xml = format!("<{}", self.root);
        let mut records = reader.records()?.peekable();
        if records.peek().is_none() {
            xml.push_str("/>");
            return Ok(xml);
        }
        xml.push('>');
        for row in records {
            let row = row?;
            let _ = write!(xml, "<{}", self.record);
            if let Some(name) = &self.row_attr {
                attribute(&mut xml, name, &row.offset().to_string(), Markup::XmlAttribute);
            }
            let formatted = self
                .formatter
                .as_ref()
                .map(|format| format(row.as_slice().to_vec()));
            let cells = formatted.as_deref().unwrap_or(row.as_slice());
            if cells.is_empty() {
                xml.push_str("/>");
                continue;
            }
            xml.push('>');
            for (index, cell) in cells.iter().enumerate() {
                let key = column_key(&row, index);
                let tag = self.field.as_deref().unwrap_or(&key);
                let text = cell.as_deref().unwrap_or_default();
                if !xml_name(tag) || !xml_value(text) || !xml_value(&key) {
                    return Err(CsvError::Markup);
                }
                let _ = write!(xml, "<{tag}");
                if let Some(name) = &self.column_attr {
                    attribute(&mut xml, name, &key, Markup::XmlAttribute);
                }
                xml.push('>');
                escaped(&mut xml, text, Markup::XmlText);
                let _ = write!(xml, "</{tag}>");
            }
            let _ = write!(xml, "</{}>", self.record);
        }
        let _ = write!(xml, "</{}>", self.root);
        Ok(xml)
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
