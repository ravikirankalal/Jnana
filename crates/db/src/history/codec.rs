//! The stored form of a result: a canonical byte encoding of its columns
//! (names and server types) and rows, its SHA-256 (the dedup key), and the
//! zstd-compressed bytes kept in `results.data`.
//!
//! Encoding (little-endian): `b"JRS1"`, u32 column count, each column as
//! two strings (name, type), u32 row count, then every cell row-major: a
//! tag byte (0 NULL, 1 value) and, for a value, a string. A string is a u32
//! byte length and UTF-8 bytes.

use anyhow::{Context as _, Result, bail};

use crate::{Column, ResultSet};

const MAGIC: &[u8; 4] = b"JRS1";
/// zstd level: fast, and results are small (at most the per-result limit).
const ZSTD_LEVEL: i32 = 3;

/// A result as captured for History: complete (never cut by a limit).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CapturedResult {
    /// `(name, type)` of each column.
    pub columns: Vec<(String, String)>,
    /// Row-major; `cells.len()` is a multiple of the column count.
    pub cells: Vec<Option<Box<str>>>,
}

impl CapturedResult {
    pub fn row_count(&self) -> usize {
        if self.columns.is_empty() { 0 } else { self.cells.len() / self.columns.len() }
    }

    pub fn from_result_set(rs: &ResultSet) -> Self {
        Self {
            columns: rs.columns.iter().map(|c| (c.name.clone(), c.type_name.clone())).collect(),
            cells: rs.cells.clone(),
        }
    }

    /// The canonical encoding (what is hashed and compressed).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(encoded_len_estimate(self));
        out.extend_from_slice(MAGIC);
        put_u32(&mut out, self.columns.len());
        for (name, ty) in &self.columns {
            put_str(&mut out, name);
            put_str(&mut out, ty);
        }
        put_u32(&mut out, self.row_count());
        for cell in &self.cells {
            match cell {
                None => out.push(0),
                Some(v) => {
                    out.push(1);
                    put_str(&mut out, v);
                }
            }
        }
        out
    }
}

fn encoded_len_estimate(r: &CapturedResult) -> usize {
    let cols: usize = r.columns.iter().map(|(n, t)| n.len() + t.len() + 8).sum();
    let cells: usize = r.cells.iter().map(|c| c.as_ref().map_or(1, |v| v.len() + 5)).sum();
    12 + cols + cells
}

/// Bytes one cell adds to the encoding (for the size limit while capturing).
pub(crate) fn cell_bytes(cell: &Option<Box<str>>) -> usize {
    cell.as_ref().map_or(1, |v| v.len() + 5)
}

/// Bytes one column adds to the encoding.
pub(crate) fn column_bytes(c: &Column) -> usize {
    c.name.len() + c.type_name.len() + 8
}

/// Fixed bytes of every encoding.
pub(crate) const HEADER_BYTES: usize = 12;

fn put_u32(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&(n as u32).to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    let d = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

pub(crate) fn compress(bytes: &[u8]) -> Result<Vec<u8>> {
    zstd::bulk::compress(bytes, ZSTD_LEVEL).context("compressing a result")
}

/// `size`: the encoding's length, stored with the result.
pub(crate) fn decompress(data: &[u8], size: usize) -> Result<Vec<u8>> {
    zstd::bulk::decompress(data, size.max(1)).context("decompressing a result")
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len());
        let Some(end) = end else { bail!("truncated result") };
        let s = &self.bytes[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn u32(&mut self) -> Result<usize> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }

    fn str(&mut self) -> Result<&'a str> {
        let n = self.u32()?;
        std::str::from_utf8(self.take(n)?).context("a result string is not UTF-8")
    }
}

/// The result an encoding holds.
pub(crate) fn decode(bytes: &[u8]) -> Result<ResultSet> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != MAGIC {
        bail!("unknown result format");
    }
    let ncols = r.u32()?;
    let mut columns = Vec::with_capacity(ncols.min(4096));
    for _ in 0..ncols {
        let name = r.str()?;
        let ty = r.str()?;
        columns.push(Column::new(name, ty));
    }
    let nrows = r.u32()?;
    let total = nrows.checked_mul(ncols).context("bad result size")?;
    let mut cells = Vec::with_capacity(total.min(1 << 20));
    for _ in 0..total {
        match r.take(1)?[0] {
            0 => cells.push(None),
            1 => cells.push(Some(r.str()?.into())),
            t => bail!("bad cell tag {t}"),
        }
    }
    Ok(ResultSet { columns, cells, truncated: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn sample(rows: usize) -> CapturedResult {
        let mut cells = Vec::new();
        for i in 0..rows {
            cells.push(Some(i.to_string().into()));
            cells.push(if i % 3 == 0 { None } else { Some(format!("name {i}").into()) });
        }
        CapturedResult { columns: vec![("id".into(), "INT4".into()), ("name".into(), "TEXT".into())], cells }
    }

    #[test]
    fn round_trips_through_zstd() {
        let r = sample(50);
        let enc = r.encode();
        assert_eq!(enc.len(), encoded_len_estimate(&r), "the estimate is exact");
        let z = compress(&enc).unwrap();
        let back = decode(&decompress(&z, enc.len()).unwrap()).unwrap();
        assert_eq!(back.columns.len(), 2);
        assert_eq!(back.columns[1].type_name, "TEXT");
        assert_eq!(back.row_count(), 50);
        assert_eq!(back.cell(0, 1), None);
        assert_eq!(back.cell(1, 1), Some("name 1"));
        assert_eq!(CapturedResult::from_result_set(&back), r);
    }

    #[test]
    fn hash_covers_column_names_types_and_cells() {
        let base = sample(3);
        let h = sha256(&base.encode());
        let mut renamed = base.clone();
        renamed.columns[0].0 = "ID".into();
        let mut retyped = base.clone();
        retyped.columns[0].1 = "INT8".into();
        let mut null_vs_empty = base.clone();
        null_vs_empty.cells[1] = Some("".into());
        for other in [renamed, retyped, null_vs_empty] {
            assert_ne!(sha256(&other.encode()), h);
        }
        assert_eq!(sha256(&sample(3).encode()), h);
        // Zero columns and zero rows still encode.
        assert!(decode(&CapturedResult::default().encode()).unwrap().columns.is_empty());
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode(b"nope").is_err());
        let mut enc = sample(2).encode();
        enc.truncate(enc.len() - 2);
        assert!(decode(&enc).is_err());
    }
}
