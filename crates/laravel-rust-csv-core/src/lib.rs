//! Framework-free counterparts to PHP's `League\Csv` reader, writer, and tabular utilities.
//!
//! # Read and query CSV
//!
//! Like PHP's `Reader::getRecords`, records retain their original offsets.
//!
//! ```
//! use laravel_rust_csv_core::{Comparison, Reader, Statement, Value};
//!
//! let csv = Reader::from_str("item,count\nmarker,2\nfolder,5\n")
//!     .escape(None)
//!     .header_offset(Some(0))?;
//! let matches = Statement::new()
//!     .and_where("count", Value::Int(3), Comparison::GreaterThan)
//!     .process(&csv)?;
//! assert_eq!(matches.records()[0].get_by_name("item"), Some("folder"));
//! # Ok::<(), laravel_rust_csv_core::CsvError>(())
//! ```
//!
//! # Write spreadsheet-safe output
//!
//! Apply `EscapeFormula` after any other PHP-equivalent `Writer::addFormatter`
//! transformations when writing spreadsheet exports with user-supplied cells.
//!
//! ```
//! use laravel_rust_csv_core::{EscapeFormula, Writer};
//!
//! let guard = EscapeFormula::strict();
//! let mut out = Writer::new(Vec::new())
//!     .escape(None)?
//!     .add_formatter(move |row| guard.escape_record(row));
//! out.insert_one([Some("=1+1".to_owned())])?;
//! assert_eq!(out.to_bytes(), b"'=1+1\n");
//! # Ok::<(), laravel_rust_csv_core::CsvError>(())
//! ```

mod bom;
mod buffer;
mod charset;
mod control;
mod converters;
mod error;
mod escape_formula;
mod fragment;
mod http_headers;
mod limits;
mod reader;
mod record;
mod statement;
mod writer;

pub use bom::Bom;
pub use buffer::Buffer;
pub use charset::{CharsetConverter, Info, SwapDelimiter};
pub use control::CsvControl;
pub use converters::{HtmlConverter, JsonConverter, JsonFormat, XmlConverter};
pub use error::{CsvError, LimitKind, Result};
pub use escape_formula::EscapeFormula;
pub use fragment::FragmentFinder;
pub use http_headers::HttpHeaders;
pub use limits::Limits;
pub use reader::{CsvStreamReader, Reader, Records};
pub use record::Record;
pub use statement::{ColumnRef, Comparison, ResultSet, SortDirection, Statement, Value};
pub use writer::{ColumnConsistency, Quoting, Writer};
