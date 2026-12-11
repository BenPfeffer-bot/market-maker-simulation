//! Tables to Parquet files: the low-level column writer of the `parquet` crate, one row group,
//! Snappy (Apache Parquet file format, <https://parquet.apache.org/docs/file-format/>).

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use parquet::basic::{Compression, LogicalType, Repetition, Type as Physical};
use parquet::data_type::{BoolType, ByteArray, ByteArrayType, DoubleType, Int64Type};
use parquet::errors::ParquetError;
use parquet::file::properties::WriterProperties;
use parquet::file::writer::SerializedFileWriter;
use parquet::schema::types::Type;
use serde_json::Value;

use crate::{ColType, Column, Table};

/// Export errors.
#[derive(Debug)]
pub enum ExportError {
    Io(std::io::Error),
    Parquet(ParquetError),
    /// The output directory already holds files: an export never mixes with another one.
    NotEmpty(std::path::PathBuf),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Io(e) => write!(f, "io: {e}"),
            ExportError::Parquet(e) => write!(f, "parquet: {e}"),
            ExportError::NotEmpty(d) => write!(
                f,
                "{} is not empty: export into a new or empty directory",
                d.display()
            ),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        ExportError::Io(e)
    }
}

impl From<ParquetError> for ExportError {
    fn from(e: ParquetError) -> Self {
        ExportError::Parquet(e)
    }
}

fn field(c: &Column) -> Result<Arc<Type>, ParquetError> {
    let physical = match c.ty {
        ColType::Bool => Physical::BOOLEAN,
        ColType::Int64 => Physical::INT64,
        ColType::Double => Physical::DOUBLE,
        ColType::Str | ColType::Json => Physical::BYTE_ARRAY,
    };
    let logical = matches!(c.ty, ColType::Str | ColType::Json).then_some(LogicalType::String);
    let repetition = match c.required {
        true => Repetition::REQUIRED,
        false => Repetition::OPTIONAL,
    };
    Ok(Arc::new(
        Type::primitive_type_builder(&c.name, physical)
            .with_repetition(repetition)
            .with_logical_type(logical)
            .build()?,
    ))
}

/// The present values of a column, converted, and its definition levels (1 present, 0 null;
/// none for a required column).
fn present<T>(c: &Column, convert: impl Fn(&Value) -> T) -> (Vec<T>, Option<Vec<i16>>) {
    let values = c.values.iter().flatten().map(convert).collect();
    let levels = (!c.required).then(|| c.values.iter().map(|v| i16::from(v.is_some())).collect());
    (values, levels)
}

/// A STRING column holds the string; a JSON one the JSON text of every value, strings too.
fn text(v: &Value) -> ByteArray {
    ByteArray::from(v.as_str().expect("a string column"))
}

fn json(v: &Value) -> ByteArray {
    ByteArray::from(v.to_string().as_str())
}

/// Writes one table as `path`.
pub fn write_table(table: &Table, path: &Path) -> Result<(), ExportError> {
    let fields = table.columns.iter().map(field).collect::<Result<_, _>>()?;
    let schema = Type::group_type_builder("schema")
        .with_fields(fields)
        .build()?;
    let props = WriterProperties::builder()
        .set_compression(Compression::SNAPPY)
        .set_created_by(format!("infl-export {}", env!("CARGO_PKG_VERSION")))
        .build();
    let mut writer =
        SerializedFileWriter::new(File::create(path)?, Arc::new(schema), Arc::new(props))?;
    let mut group = writer.next_row_group()?;
    for c in &table.columns {
        let mut col = group.next_column()?.expect("one writer per column");
        match c.ty {
            ColType::Bool => {
                let (v, d) = present(c, |v| v.as_bool().expect("a bool column"));
                col.typed::<BoolType>()
                    .write_batch(&v, d.as_deref(), None)?;
            }
            ColType::Int64 => {
                let (v, d) = present(c, |v| v.as_i64().expect("an int column"));
                col.typed::<Int64Type>()
                    .write_batch(&v, d.as_deref(), None)?;
            }
            ColType::Double => {
                let (v, d) = present(c, |v| v.as_f64().expect("a number column"));
                col.typed::<DoubleType>()
                    .write_batch(&v, d.as_deref(), None)?;
            }
            ColType::Str | ColType::Json => {
                let convert = if c.ty == ColType::Str { text } else { json };
                let (v, d) = present(c, convert);
                col.typed::<ByteArrayType>()
                    .write_batch(&v, d.as_deref(), None)?;
            }
        }
        col.close()?;
    }
    group.close()?;
    writer.close()?;
    Ok(())
}
