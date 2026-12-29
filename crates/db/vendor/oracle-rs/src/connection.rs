//! Oracle database connection
//!
//! This module provides the main `Connection` type for interacting with Oracle databases.
//!
//! # Example
//!
//! ```rust,ignore
//! use oracle_rs::{Connection, Config};
//!
//! #[tokio::main]
//! async fn main() -> oracle_rs::Result<()> {
//!     // Create a connection
//!     let conn = Connection::connect("localhost:1521/ORCLPDB1", "user", "password").await?;
//!
//!     // Execute a query
//!     let rows = conn.query("SELECT * FROM employees WHERE department_id = :1", &[&10]).await?;
//!
//!     for row in rows {
//!         println!("{:?}", row);
//!     }
//!
//!     // Commit and close
//!     conn.commit().await?;
//!     conn.close().await?;
//!     Ok(())
//! }
//! ```

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;
use bytes::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Mutex;

use crate::batch::{BatchBinds, BatchResult};
use crate::buffer::{ReadBuffer, WriteBuffer};
use crate::transport::{TlsConfig, TlsOracleStream, connect_tls};
use crate::capabilities::Capabilities;
use crate::config::{Config, ServiceMethod, Via};
use crate::constants::{BindDirection, FetchOrientation, FunctionCode, MessageType, OracleType, PacketType, PACKET_HEADER_SIZE};
use crate::cursor::{ScrollableCursor, ScrollResult};
use crate::error::{Error, Result};
use crate::implicit::{ImplicitResult, ImplicitResults};
use crate::messages::{AcceptMessage, AuthMessage, AuthPhase, ConnectMessage, ExecuteMessage, ExecuteOptions, FetchMessage, LobOpMessage};
use crate::packet::Packet;
use crate::row::{Row, Value};
use crate::statement::{BindParam, ColumnInfo, Statement, StatementType};
use crate::types::{LobData, LobLocator, LobValue};
use crate::statement_cache::StatementCache;

/// jnana patch: what a row shows for a value this driver cannot decode, in
/// place of its bytes. U+FDD0, a noncharacter no server's text holds, leads
/// it: Jnana's mark of a stand-in, which is never a key, a copy or an export
/// of the value.
fn undecodable(what: &str) -> Value {
    Value::String(format!("\u{FDD0}<undecodable {what}>"))
}

/// jnana patch: a ROWID as rows carry it (python-oracledb's `read_rowid`): a
/// length byte, then the address's parts, each length-prefixed.
fn parse_rowid_value(buf: &mut ReadBuffer) -> Result<Value> {
    let length = buf.read_u8()?;
    if length == 0 || length == 0xFF {
        return Ok(Value::Null);
    }
    let rba = buf.read_ub4()?;
    let partition_id = buf.read_ub2()?;
    buf.skip(1)?;
    let block_num = buf.read_ub4()?;
    let slot_num = buf.read_ub2()?;
    Ok(Value::RowId(crate::types::RowId::new(rba, partition_id, block_num, slot_num)))
}

/// jnana patch: a UROWID (python-oracledb's `read_urowid`): its length, then
/// the bytes, the first saying physical (a ROWID) or logical (`*` and base64).
fn parse_urowid_value(buf: &mut ReadBuffer) -> Result<Value> {
    // A NULL one is a single 0, which reads as no bytes rather than none.
    if buf.read_bytes_with_length()?.is_none_or(|b| b.is_empty()) {
        return Ok(Value::Null);
    }
    let Some(data) = buf.read_bytes_with_length()? else { return Ok(Value::Null) };
    Ok(match data.first() {
        None => Value::Null,
        Some(1) if data.len() >= 13 => Value::RowId(crate::types::decode_rowid(&data)?),
        Some(_) => Value::String(logical_rowid(&data[1..])),
    })
}

/// jnana patch: a logical ROWID's text, `*` then its bytes in Oracle's base64
/// (no padding).
fn logical_rowid(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::from("*");
    for chunk in data.chunks(3) {
        let bits = (0..3).fold(0u32, |acc, i| (acc << 8) | u32::from(chunk.get(i).copied().unwrap_or(0)));
        for i in 0..=chunk.len() {
            text.push(char::from(ALPHABET[((bits >> (18 - 6 * i)) & 0x3F) as usize]));
        }
    }
    text
}

/// jnana patch: refuses a statement with a bind `params` gives no value
/// for, before anything is sent: the server would wait for the value and
/// the call would never end (a typed `:name` in SQL that binds nothing).
fn unbound_check(statement: &Statement, params: &[Value]) -> Result<()> {
    match statement.first_unbound(params.len()) {
        Some(name) => Err(Error::OracleError {
            code: 1008,
            message: format!("ORA-01008: not all variables bound: :{name} has no value"),
        }),
        None => Ok(()),
    }
}

/// Connection state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    /// Not connected
    Disconnected,
    /// TCP connection established
    Connected,
    /// Protocol negotiation complete
    ProtocolNegotiated,
    /// Data types negotiated
    DataTypesNegotiated,
    /// Fully authenticated and ready
    Ready,
    /// Connection is closed
    Closed,
}

/// Options for query execution
#[derive(Debug, Clone)]
pub struct QueryOptions {
    /// Number of rows to prefetch
    pub prefetch_rows: u32,
    /// Array size for batch operations
    pub array_size: u32,
    /// Whether to auto-commit after DML
    pub auto_commit: bool,
}

impl Default for QueryOptions {
    fn default() -> Self {
        Self {
            prefetch_rows: 100,
            array_size: 100,
            auto_commit: false,
        }
    }
}

/// Result set from a query
#[derive(Debug)]
pub struct QueryResult {
    /// Column information
    pub columns: Vec<ColumnInfo>,
    /// Rows returned
    pub rows: Vec<Row>,
    /// Number of rows affected (for DML)
    pub rows_affected: u64,
    /// Whether there are more rows to fetch
    pub has_more_rows: bool,
    /// Cursor ID for subsequent fetches (needed for fetch_more)
    pub cursor_id: u16,
}

impl QueryResult {
    /// Create an empty query result
    pub fn empty() -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            rows_affected: 0,
            has_more_rows: false,
            cursor_id: 0,
        }
    }

    /// Get the number of columns
    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    /// Get the number of rows
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Check if the result is empty
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Get a column by name
    pub fn column_by_name(&self, name: &str) -> Option<&ColumnInfo> {
        self.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Get column index by name
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Iterate over rows
    pub fn iter(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter()
    }

    /// Get a single row (first row)
    pub fn first(&self) -> Option<&Row> {
        self.rows.first()
    }
}

impl IntoIterator for QueryResult {
    type Item = Row;
    type IntoIter = std::vec::IntoIter<Row>;

    fn into_iter(self) -> Self::IntoIter {
        self.rows.into_iter()
    }
}

/// Result from executing a PL/SQL block with OUT parameters
#[derive(Debug)]
pub struct PlsqlResult {
    /// OUT parameter values indexed by position (0-based)
    pub out_values: Vec<Value>,
    /// Number of rows affected (if applicable)
    pub rows_affected: u64,
    /// Cursor ID (if the result contains a REF CURSOR)
    pub cursor_id: Option<u16>,
    /// Implicit result sets returned via DBMS_SQL.RETURN_RESULT
    pub implicit_results: ImplicitResults,
}

impl PlsqlResult {
    /// Create an empty PL/SQL result
    pub fn empty() -> Self {
        Self {
            out_values: Vec::new(),
            rows_affected: 0,
            cursor_id: None,
            implicit_results: ImplicitResults::new(),
        }
    }

    /// Get an OUT value by position (0-based)
    pub fn get(&self, index: usize) -> Option<&Value> {
        self.out_values.get(index)
    }

    /// Get a string OUT value by position
    pub fn get_string(&self, index: usize) -> Option<&str> {
        self.out_values.get(index).and_then(|v| v.as_str())
    }

    /// Get an integer OUT value by position
    pub fn get_integer(&self, index: usize) -> Option<i64> {
        self.out_values.get(index).and_then(|v| v.as_i64())
    }

    /// Get a float OUT value by position
    pub fn get_float(&self, index: usize) -> Option<f64> {
        self.out_values.get(index).and_then(|v| v.as_f64())
    }

    /// Get a cursor ID from OUT value by position (for REF CURSOR)
    pub fn get_cursor_id(&self, index: usize) -> Option<u16> {
        self.out_values.get(index).and_then(|v| v.as_cursor_id())
    }
}

/// Server information obtained during connection
#[derive(Debug, Clone, Default)]
pub struct ServerInfo {
    /// Oracle version string
    pub version: String,
    /// Server banner
    pub banner: String,
    /// Session ID (SID)
    pub session_id: u32,
    /// Serial number
    pub serial_number: u32,
    /// Instance name
    pub instance_name: Option<String>,
    /// Service name
    pub service_name: Option<String>,
    /// Database name
    pub database_name: Option<String>,
    /// Negotiated protocol version
    pub protocol_version: u16,
    /// Whether server supports OOB (out of band) data
    pub supports_oob: bool,
}

/// Stream type that can be either plain TCP or TLS-encrypted
enum OracleStream {
    /// Plain TCP connection
    Plain(TcpStream),
    /// TLS-encrypted connection
    Tls(TlsOracleStream),
}

impl OracleStream {
    async fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        match self {
            OracleStream::Plain(stream) => {
                AsyncReadExt::read_exact(stream, buf).await?;
                Ok(())
            }
            OracleStream::Tls(stream) => {
                AsyncReadExt::read_exact(stream, buf).await?;
                Ok(())
            }
        }
    }

    async fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        match self {
            OracleStream::Plain(stream) => stream.write_all(buf).await,
            OracleStream::Tls(stream) => stream.write_all(buf).await,
        }
    }

    async fn flush(&mut self) -> std::io::Result<()> {
        match self {
            OracleStream::Plain(stream) => stream.flush().await,
            OracleStream::Tls(stream) => stream.flush().await,
        }
    }

}

/// Internal connection state shared across async operations
struct ConnectionInner {
    stream: Option<OracleStream>,
    capabilities: Capabilities,
    state: ConnectionState,
    server_info: ServerInfo,
    sdu_size: u16,
    large_sdu: bool,
    /// Sequence number for TTC messages (increments per message)
    sequence_number: u8,
    /// Statement cache for prepared statement reuse
    statement_cache: Option<StatementCache>,
    /// Server cursors that are finished with and wait to be closed; they are
    /// sent as a piggyback ahead of the next request (jnana patch).
    cursors_to_close: Vec<u16>,
    /// Last row each open cursor returned, the base for "same as the
    /// previous row" columns at the start of its next fetch (jnana patch).
    last_rows: std::collections::HashMap<u16, Vec<Value>>,
    /// A request went out and its answer is not read to its end (jnana
    /// patch 30, see [`Call`]).
    unanswered: bool,
    /// jnana patch 48: the connect data a REDIRECT gave, sent in place of the
    /// configuration's, with the packet's redirect flag.
    redirect_data: Option<String>,
    /// The server takes urgent data for breaks, and wants the check of it
    /// at connect (jnana patch 46).
    oob: bool,
    oob_check: bool,
    /// The server's BREAK marker was met and reset since the last call began
    /// (jnana patch 46).
    break_seen: bool,
    /// The last DATA packet read ended its response: flagged so, or not
    /// full (jnana patch 50).
    response_ended: bool,
}

/// One call's hold on the connection, from its request to the end of its
/// answer (jnana patch 30). Nothing in a response says which request it
/// answers: a call let go before [`Call::answered`] (its future dropped, or
/// an error part-way through the answer) leaves bytes that the next call
/// would read as its own, one answer behind from then on. So the connection
/// is cut instead, and the server rolls its transaction back.
struct Call<'a> {
    inner: tokio::sync::MutexGuard<'a, ConnectionInner>,
    closed: &'a AtomicBool,
}

impl std::ops::Deref for Call<'_> {
    type Target = ConnectionInner;

    fn deref(&self) -> &ConnectionInner {
        &self.inner
    }
}

impl std::ops::DerefMut for Call<'_> {
    fn deref_mut(&mut self) -> &mut ConnectionInner {
        &mut self.inner
    }
}

impl Call<'_> {
    /// Passes `result` on. Rows, or the server's own error, mean the whole
    /// answer was read; so does a message the driver doesn't know in a
    /// response whose last packet was read (jnana patch 50). Anything else
    /// leaves the exchange open.
    fn answered<T>(&mut self, result: Result<T>) -> Result<T> {
        let read = matches!(result, Ok(_) | Err(Error::OracleError { .. }))
            || matches!(result, Err(Error::UnknownMessage(_))) && self.inner.response_ended;
        if read {
            self.inner.unanswered = false;
        }
        result
    }
}

impl Drop for Call<'_> {
    fn drop(&mut self) {
        if self.inner.unanswered {
            self.closed.store(true, Ordering::Relaxed);
            self.inner.cut();
        }
    }
}

/// Most cursor ids sent in one close-cursors piggyback (jnana patch); the rest
/// wait for the next request.
const MAX_CURSORS_PER_PIGGYBACK: usize = 64;

impl ConnectionInner {
    /// Queue a server cursor for closing (jnana patch). Only when the statement
    /// cache is off: with the cache on, cursors belong to cached statements,
    /// which re-execute them by id.
    fn queue_cursor_close(&mut self, cursor_id: u16) {
        self.last_rows.remove(&cursor_id);
        if cursor_id != 0 && self.statement_cache.is_none() && !self.cursors_to_close.contains(&cursor_id) {
            self.cursors_to_close.push(cursor_id);
        }
    }

    /// If cursors wait to be closed and `data` is a single DATA packet that
    /// starts with a function message, returns the packet with a close-cursors
    /// piggyback placed before that message (jnana patch).
    ///
    /// The driver never closed cursors, so every statement left one open and a
    /// session failed with ORA-01000 after `open_cursors` statements (300 by
    /// default). As in python-oracledb (`_write_close_cursors_piggyback`), the
    /// piggyback takes the request's sequence number and the function message
    /// gets the next one. The server sends no reply for a piggyback.
    fn with_close_cursors_piggyback(&mut self, data: &[u8]) -> Result<Option<Vec<u8>>> {
        const BODY: usize = PACKET_HEADER_SIZE + 2; // header + data flags
        const SEQ_OFFSET: usize = BODY + 2; // message type, function code, sequence number
        if self.cursors_to_close.is_empty()
            || data.len() <= SEQ_OFFSET
            || data[4] != PacketType::Data as u8
            || data[BODY] != MessageType::Function as u8
        {
            return Ok(None);
        }
        let declared = if self.large_sdu {
            u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize
        } else {
            u16::from_be_bytes([data[0], data[1]]) as usize
        };
        if declared != data.len() {
            return Ok(None); // not exactly one packet
        }

        let count = self.cursors_to_close.len().min(MAX_CURSORS_PER_PIGGYBACK);
        let mut piggyback = WriteBuffer::new();
        piggyback.write_u8(MessageType::Piggyback as u8)?;
        piggyback.write_u8(FunctionCode::CloseCursors as u8)?;
        piggyback.write_u8(data[SEQ_OFFSET])?;
        if self.capabilities.ttc_field_version >= 18 {
            piggyback.write_ub8(0)?; // token number
        }
        piggyback.write_u8(1)?; // pointer to the cursor id array
        piggyback.write_ub4(count as u32)?;
        for id in &self.cursors_to_close[..count] {
            piggyback.write_ub4(u32::from(*id))?;
        }
        let piggyback = piggyback.as_slice().to_vec();

        let total = data.len() + piggyback.len();
        let limit = if self.large_sdu { self.sdu_size as usize } else { (self.sdu_size as usize).min(u16::MAX as usize) };
        if total > limit {
            return Ok(None); // no room in this packet; try with the next request
        }

        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&data[..BODY]);
        out.extend_from_slice(&piggyback);
        out.extend_from_slice(&data[BODY..]);
        if self.large_sdu {
            out[..4].copy_from_slice(&(total as u32).to_be_bytes());
        } else {
            out[..2].copy_from_slice(&(total as u16).to_be_bytes());
        }
        out[SEQ_OFFSET + piggyback.len()] = self.next_sequence_number();
        self.cursors_to_close.drain(..count);
        Ok(Some(out))
    }

    fn new_with_cache(cache_size: usize) -> Self {
        Self {
            stream: None,
            capabilities: Capabilities::default(),
            state: ConnectionState::Disconnected,
            server_info: ServerInfo::default(),
            sdu_size: 8192,
            large_sdu: false,
            sequence_number: 0,
            statement_cache: if cache_size > 0 {
                Some(StatementCache::new(cache_size))
            } else {
                None
            },
            cursors_to_close: Vec::new(),
            last_rows: std::collections::HashMap::new(),
            unanswered: false,
            oob: false,
            oob_check: false,
            redirect_data: None,
            break_seen: false,
            response_ended: false,
        }
    }

    /// jnana patch 46: a break was sent and the call it was meant for has
    /// ended. What the server still says of it (a BREAK marker, the reset,
    /// ORA-01013) is read and thrown away, so that the next statement never
    /// gets it. Nothing left over is waited for briefly when the call itself
    /// already met the marker. `Err`: the exchange was left part-read.
    async fn drop_late_break(&mut self) -> Result<()> {
        let Some(OracleStream::Plain(tcp)) = &self.stream else { return Ok(()) };
        let wait = if self.break_seen { LEFTOVER_AFTER_RESET } else { LEFTOVER_WAIT };
        // Peeked, so that giving up takes no byte from the stream.
        let mut byte = [0u8; 1];
        match tokio::time::timeout(wait, tcp.peek(&mut byte)).await {
            Err(_) => return Ok(()),
            Ok(Ok(n)) if n > 0 => {}
            Ok(_) => return Err(Error::ConnectionClosed),
        }
        let answered = tokio::time::timeout(LEFTOVER_WAIT, async {
            let packet = self.receive().await?;
            if packet.len() <= 4 || packet[4] != PacketType::Marker as u8 {
                return Err(Error::Protocol("unexpected data after a break".to_string()));
            }
            self.exchange_reset(&packet).await.map(|data| data.is_some())
        })
        .await
        .map_err(|_| Error::ConnectionClosed)??;
        if answered {
            return Ok(());
        }
        // A server may send no error after the reset: then there is nothing
        // to throw away, and the connection is in step.
        let Some(OracleStream::Plain(tcp)) = &self.stream else { return Ok(()) };
        match tokio::time::timeout(LEFTOVER_AFTER_RESET, tcp.peek(&mut byte)).await {
            Err(_) => return Ok(()),
            Ok(Ok(n)) if n > 0 => {}
            Ok(_) => return Err(Error::ConnectionClosed),
        }
        tokio::time::timeout(LEFTOVER_WAIT, self.read_break_error())
            .await
            .map_err(|_| Error::ConnectionClosed)?
            .map(drop)
    }

    /// Ends the connection for good, without a logoff (jnana patch 30). A
    /// plain socket is shut down as well as dropped: the [`BreakHandle`]'s
    /// duplicate would keep it open, and the server would not hear of it.
    fn cut(&mut self) {
        self.state = ConnectionState::Closed;
        self.unanswered = false;
        self.cursors_to_close.clear();
        self.last_rows.clear();
        if let Some(OracleStream::Plain(tcp)) = self.stream.take() {
            let _ = socket2::SockRef::from(&tcp).shutdown(std::net::Shutdown::Both);
        }
    }

    /// Get the next sequence number (auto-increments, wraps at 255 to 1)
    fn next_sequence_number(&mut self) -> u8 {
        self.sequence_number = self.sequence_number.wrapping_add(1);
        if self.sequence_number == 0 {
            self.sequence_number = 1;
        }
        self.sequence_number
    }

    async fn send(&mut self, data: &[u8]) -> Result<()> {
        // jnana patch: close finished cursors along with this request.
        let with_piggyback = self.with_close_cursors_piggyback(data)?;
        let data = with_piggyback.as_deref().unwrap_or(data);
        // jnana patch: a DATA packet longer than the negotiated SDU (a long
        // statement, e.g. a 30 KB script) must go out as several packets. Sent
        // as one, the server dropped the connection ("Broken pipe").
        if data.len() > self.sdu_size as usize
            && data.len() > PACKET_HEADER_SIZE + 2
            && data[4] == PacketType::Data as u8
        {
            let data_flags = u16::from_be_bytes([data[PACKET_HEADER_SIZE], data[PACKET_HEADER_SIZE + 1]]);
            let payload = data[PACKET_HEADER_SIZE + 2..].to_vec();
            return self.send_multi_packet(&payload, data_flags).await;
        }
        // jnana patch 30: from here an answer is owed (set before the write,
        // which may itself be cut part-way).
        self.unanswered = true;
        if let Some(stream) = &mut self.stream {
            stream.write_all(data).await?;
            stream.flush().await?;
            Ok(())
        } else {
            Err(Error::ConnectionClosed)
        }
    }

    /// Send a payload that may need to be split across multiple packets.
    ///
    /// This is used for large LOB writes and other operations where the payload
    /// exceeds the SDU size. The payload is split into multiple DATA packets,
    /// each with proper headers.
    ///
    /// # Arguments
    /// * `payload` - The raw message payload (without packet header or data flags)
    /// * `data_flags` - The data flags for the first packet (typically 0)
    async fn send_multi_packet(&mut self, payload: &[u8], data_flags: u16) -> Result<()> {
        self.unanswered = true; // jnana patch 30
        let stream = self.stream.as_mut().ok_or(Error::ConnectionClosed)?;

        // Calculate max payload per packet: SDU - header (8) - data flags (2)
        let max_payload_per_packet = self.sdu_size as usize - PACKET_HEADER_SIZE - 2;

        let mut offset = 0;
        let mut is_first = true;

        while offset < payload.len() {
            let remaining = payload.len() - offset;
            let chunk_size = std::cmp::min(remaining, max_payload_per_packet);
            let is_last = offset + chunk_size >= payload.len();

            // Build packet
            let packet_len = PACKET_HEADER_SIZE + 2 + chunk_size; // header + data flags + payload
            let mut packet = Vec::with_capacity(packet_len);

            // Header
            if self.large_sdu {
                packet.extend_from_slice(&(packet_len as u32).to_be_bytes());
            } else {
                packet.extend_from_slice(&(packet_len as u16).to_be_bytes());
                packet.extend_from_slice(&[0, 0]); // Checksum
            }
            packet.push(PacketType::Data as u8);
            packet.push(0); // Flags
            packet.extend_from_slice(&[0, 0]); // Header checksum

            // Data flags - only include on first packet
            if is_first {
                packet.extend_from_slice(&data_flags.to_be_bytes());
                is_first = false;
            } else {
                // Continuation packets still need data flags position but value is 0
                packet.extend_from_slice(&0u16.to_be_bytes());
            }

            // Payload chunk
            packet.extend_from_slice(&payload[offset..offset + chunk_size]);

            // Send this packet
            stream.write_all(&packet).await?;

            offset += chunk_size;

            // Don't flush until the last packet to improve performance
            if is_last {
                stream.flush().await?;
            }
        }

        Ok(())
    }

    async fn receive(&mut self) -> Result<bytes::Bytes> {
        if let Some(stream) = &mut self.stream {
            // Read packet header first (always 8 bytes)
            // large_sdu only affects how the length field is interpreted, not header size
            let mut header_buf = vec![0u8; PACKET_HEADER_SIZE];
            stream.read_exact(&mut header_buf).await?;

            // Parse header to get payload length
            // In large_sdu mode, first 4 bytes are length; otherwise first 2 bytes
            let packet_len = if self.large_sdu {
                u32::from_be_bytes([header_buf[0], header_buf[1], header_buf[2], header_buf[3]])
                    as usize
            } else {
                u16::from_be_bytes([header_buf[0], header_buf[1]]) as usize
            };

            // Read remaining payload
            let payload_len = packet_len.saturating_sub(PACKET_HEADER_SIZE);
            let mut payload_buf = vec![0u8; payload_len];
            if payload_len > 0 {
                stream.read_exact(&mut payload_buf).await?;
            }

            // Combine header and payload
            let mut full_packet = header_buf.clone();
            full_packet.extend(payload_buf);

            // jnana patch 50.
            if full_packet[4] == PacketType::Data as u8 && full_packet.len() >= PACKET_HEADER_SIZE + 2 {
                use crate::constants::data_flags::{END_OF_RESPONSE, EOF};
                let flags = u16::from_be_bytes([full_packet[PACKET_HEADER_SIZE], full_packet[PACKET_HEADER_SIZE + 1]]);
                self.response_ended = flags & (END_OF_RESPONSE | EOF) != 0 || full_packet.len() + 64 < self.sdu_size as usize;
            }

            Ok(bytes::Bytes::from(full_packet))
        } else {
            Err(Error::ConnectionClosed)
        }
    }

    /// Appends the payload of the next DATA packet to `response` (a packet as
    /// returned by `receive`), for responses that span several packets
    /// (jnana patch).
    async fn append_next_packet(&mut self, response: &mut Vec<u8>) -> Result<()> {
        let packet = self.receive().await?;
        if packet.len() < PACKET_HEADER_SIZE + 2 || packet[4] != PacketType::Data as u8 {
            return Err(Error::Protocol("unexpected packet inside a multi-packet response".to_string()));
        }
        // Continuation packets repeat the 2-byte data flags.
        response.extend_from_slice(&packet[PACKET_HEADER_SIZE + 2..]);
        Ok(())
    }

    /// [`Self::append_next_packet`] that hands back a MARKER packet (a
    /// cancel or an error cutting a multi-packet response short) instead of
    /// failing, for the caller's reset handshake (jnana patch 29).
    async fn append_next_packet_or_marker(&mut self, response: &mut Vec<u8>) -> Result<Option<bytes::Bytes>> {
        let packet = self.receive().await?;
        if packet.len() > 4 && packet[4] == PacketType::Marker as u8 {
            return Ok(Some(packet));
        }
        if packet.len() < PACKET_HEADER_SIZE + 2 || packet[4] != PacketType::Data as u8 {
            return Err(Error::Protocol("unexpected packet inside a multi-packet response".to_string()));
        }
        response.extend_from_slice(&packet[PACKET_HEADER_SIZE + 2..]);
        Ok(None)
    }

    /// Receive a complete response that may span multiple packets
    ///
    /// This method accumulates packets until the END_OF_RESPONSE flag is detected
    /// in the data flags. It's used for operations like LOB reads that may return
    /// data spanning multiple TNS packets.
    ///
    /// Returns the combined payload of all packets (excluding headers).
    async fn receive_response(&mut self) -> Result<bytes::Bytes> {
        use crate::constants::{data_flags, MessageType};

        let mut accumulated_payload = Vec::new();
        let mut is_first_packet = true;

        loop {
            let packet = self.receive().await?;

            if packet.len() < PACKET_HEADER_SIZE {
                return Err(Error::Protocol("Packet too small".to_string()));
            }

            // Check packet type - only DATA packets can be accumulated
            let packet_type = packet[4];
            if packet_type != PacketType::Data as u8 {
                // Non-DATA packet (e.g., MARKER) - return as-is for special handling
                return Ok(packet);
            }

            // Get payload (everything after the 8-byte header)
            let payload = &packet[PACKET_HEADER_SIZE..];

            if payload.len() < 2 {
                return Err(Error::Protocol("DATA packet payload too small".to_string()));
            }

            // Read data flags (first 2 bytes of payload)
            let data_flags_value = u16::from_be_bytes([payload[0], payload[1]]);

            // Check for end of response - Python checks both flags and message type
            let has_end_flag = (data_flags_value & data_flags::END_OF_RESPONSE) != 0;
            let has_eof_flag = (data_flags_value & data_flags::EOF) != 0;

            // Also check for EndOfResponse message type (header + 3 bytes with msg type 29)
            let has_end_message = payload.len() == 3
                && payload[2] == MessageType::EndOfResponse as u8;

            // Accumulate payload first
            if is_first_packet {
                // First packet: include data flags in accumulated payload
                accumulated_payload.extend_from_slice(payload);
                is_first_packet = false;
            } else {
                // Subsequent packets: skip the data flags, append only the message data
                accumulated_payload.extend_from_slice(&payload[2..]);
            }

            // Check for end of response using data flags from this packet
            let is_end_of_response = has_end_flag || has_eof_flag || has_end_message;

            // If data flags don't indicate end, scan the ACCUMULATED message data
            // for terminal messages. We scan accumulated data (not just current packet)
            // because messages can span packet boundaries.
            let has_terminal_message = if !is_end_of_response && accumulated_payload.len() > 2 {
                self.scan_for_terminal_message(&accumulated_payload[2..])
            } else {
                false
            };

            // Check if this is the last packet
            if is_end_of_response || has_terminal_message {
                break;
            }
        }

        // Build a synthetic packet with combined payload
        let total_len = PACKET_HEADER_SIZE + accumulated_payload.len();
        let mut result = Vec::with_capacity(total_len);

        // Build header
        if self.large_sdu {
            result.extend_from_slice(&(total_len as u32).to_be_bytes());
        } else {
            result.extend_from_slice(&(total_len as u16).to_be_bytes());
            result.extend_from_slice(&[0, 0]); // Checksum
        }
        result.push(PacketType::Data as u8);
        result.push(0); // Flags
        result.extend_from_slice(&[0, 0]); // Header checksum

        // Add combined payload
        result.extend_from_slice(&accumulated_payload);

        Ok(bytes::Bytes::from(result))
    }

    /// Scan message data for terminal message types (ERROR or END_OF_RESPONSE)
    /// that indicate the response is complete.
    ///
    /// This is needed because Oracle doesn't always set the END_OF_RESPONSE flag
    /// in the data flags for LOB operations. Instead, we must detect the terminal
    /// message by parsing the message stream.
    ///
    /// NOTE: This is conservative - it only returns true if we can definitively
    /// identify a terminal message. We avoid false positives by not scanning
    /// raw byte values (which could match message type values by coincidence).
    fn scan_for_terminal_message(&self, data: &[u8]) -> bool {
        use crate::buffer::ReadBuffer;
        use crate::constants::MessageType;

        if data.is_empty() {
            return false;
        }

        // Try to parse the message stream and look for ERROR or END_OF_RESPONSE
        let mut buf = ReadBuffer::from_slice(data);

        while buf.remaining() > 0 {
            let msg_type = match buf.read_u8() {
                Ok(t) => t,
                Err(_) => return false, // Can't read, assume incomplete
            };

            // END_OF_RESPONSE is a standalone message with no additional data
            if msg_type == MessageType::EndOfResponse as u8 {
                return true;
            }

            // ERROR message indicates end of response for older Oracle
            if msg_type == MessageType::Error as u8 {
                // Error message found - this indicates end of response
                return true;
            }

            // LOB_DATA message - skip the data
            if msg_type == MessageType::LobData as u8 {
                // Read length-prefixed data and skip it
                match buf.read_raw_bytes_chunked() {
                    Ok(_) => continue,
                    Err(_) => return false, // Incomplete LOB data, need more packets
                }
            }

            // PARAMETER message (8) - this contains the updated locator and amount.
            // For LOB write responses, PARAMETER is the first message and the response
            // is relatively small (locator + error info). We can safely scan for
            // ERROR/END_OF_RESPONSE bytes because the locator doesn't contain arbitrary
            // binary data that would false-positive.
            //
            // For LOB read responses, LobData comes first and contains the actual data,
            // which might contain bytes that match ERROR (4) or END_OF_RESPONSE (29).
            // But since we skip LobData content, by the time we reach PARAMETER,
            // the remaining data is just locator + error info.
            if msg_type == MessageType::Parameter as u8 {
                let remaining = buf.remaining_bytes();
                // Check if ERROR (4) or END_OF_RESPONSE (29) appears in remaining bytes
                // This is safe because PARAMETER data (locator + amount) doesn't contain
                // arbitrary binary data that would false-positive.
                if remaining.contains(&(MessageType::Error as u8))
                    || remaining.contains(&(MessageType::EndOfResponse as u8))
                {
                    return true;
                }
                // If no terminal marker found, response might be incomplete
                return false;
            }

            // What may stand before them (jnana patch 50): without this a
            // piggyback ahead of the data made the read wait for more.
            match read_aside(msg_type, &mut buf) {
                Ok(Aside::End | Aside::CallStatus) => return true,
                Ok(Aside::Read) => continue,
                // For other unknown message types, we can't determine the end
                Err(_) => return false,
            }
        }

        false
    }

    /// Send a marker packet with the specified marker type
    async fn send_marker(&mut self, marker_type: u8) -> Result<()> {
        let mut buf = WriteBuffer::with_capacity(16);

        // Build marker packet header
        // Marker packet structure: [length][0x00][0x00][0x00][0x0c][flags][0x00][0x00] + payload
        // Payload: [0x01][0x00][marker_type]
        let payload_len = 3; // 0x01, 0x00, marker_type
        let total_len = (PACKET_HEADER_SIZE + payload_len) as u16;

        // Header. With large SDU (protocol >= 315) the length is a 4-byte field;
        // writing it as 2 bytes made the server read a bogus length and drop the
        // connection on every error (jnana patch).
        if self.large_sdu {
            buf.write_u32_be(total_len as u32)?;
        } else {
            buf.write_u16_be(total_len)?;
            buf.write_u16_be(0)?; // packet checksum
        }
        buf.write_u8(PacketType::Marker as u8)?;
        buf.write_u8(0)?; // flags
        buf.write_u16_be(0)?; // reserved

        // Payload
        buf.write_u8(0x01)?; // constant
        buf.write_u8(0x00)?; // constant
        buf.write_u8(marker_type)?;

        self.send(buf.as_slice()).await
    }

    /// Handle the reset protocol after receiving a MARKER packet
    /// This sends a reset marker, waits for the reset response, then returns the error packet
    /// Returns Err if the connection is closed after reset (some Oracle versions do this)
    /// `trigger`: the marker packet that started it. jnana patch 26: as
    /// python-oracledb's `_reset`, the RESET is always sent, and a trigger
    /// that is itself a RESET marker counts as the server's reset (waiting
    /// for another one hangs: the server sends no more).
    async fn handle_marker_reset(&mut self, trigger: &[u8]) -> Result<bytes::Bytes> {
        if let Some(packet) = self.exchange_reset(trigger).await? {
            return Ok(packet);
        }
        self.read_break_error().await
    }

    /// The RESET both ways. `Some`: a data packet came in its place.
    async fn exchange_reset(&mut self, trigger: &[u8]) -> Result<Option<bytes::Bytes>> {
        const MARKER_TYPE_RESET: u8 = 2;

        self.break_seen = true;

        // Send reset marker
        self.send_marker(MARKER_TYPE_RESET).await?;

        // Read packets until we get a reset marker back
        let trigger_is_reset = trigger.len() >= PACKET_HEADER_SIZE + 3 && trigger[PACKET_HEADER_SIZE + 2] == MARKER_TYPE_RESET;
        while !trigger_is_reset {
            let packet = self.receive().await?;
            if packet.len() < PACKET_HEADER_SIZE {
                return Err(Error::Protocol("Invalid packet received".to_string()));
            }

            let packet_type = packet[4];

            if packet_type == PacketType::Marker as u8 {
                // Check if it's a reset marker
                if packet.len() >= PACKET_HEADER_SIZE + 3 {
                    let marker_type = packet[PACKET_HEADER_SIZE + 2];
                    if marker_type == MARKER_TYPE_RESET {
                        break;
                    }
                }
            } else {
                // Non-marker packet received unexpectedly during reset wait
                return Ok(Some(packet));
            }
        }
        Ok(None)
    }

    /// The server's error after the RESET.
    async fn read_break_error(&mut self) -> Result<bytes::Bytes> {
        // Try to read the error packet (may need to skip additional marker packets first)
        // Note: Some Oracle versions (like Oracle Free) may close the connection after reset
        // instead of sending an error packet
        loop {
            match self.receive().await {
                Ok(packet) => {
                    let packet_type = packet[4];

                    if packet_type != PacketType::Marker as u8 {
                        // This should be the error data packet
                        return Ok(packet);
                    }
                    // Skip additional marker packets
                }
                Err(_) => {
                    // Connection closed after reset - Oracle Free and some versions
                    // close the connection instead of sending the error details.
                    // This typically happens when:
                    // - Table or view doesn't exist
                    // - Insufficient privileges to access the object
                    // - Invalid SQL syntax
                    return Err(Error::ConnectionClosedByServer(
                        "Query failed - Oracle closed the connection without providing error details. \
                         This typically indicates insufficient privileges or the object doesn't exist.".to_string()
                    ));
                }
            }
        }
    }
}

/// An Oracle database connection.
///
/// This is the main type for interacting with Oracle databases. It provides
/// methods for executing queries, DML statements, PL/SQL blocks, and managing
/// transactions.
///
/// Connections are created using [`Connection::connect`] or
/// [`Connection::connect_with_config`]. For connection pooling, use the
/// `deadpool-oracle` crate.
///
/// # Example
///
/// ```rust,no_run
/// use oracle_rs::{Config, Connection, Value};
///
/// # async fn example() -> oracle_rs::Result<()> {
/// // Create a connection
/// let config = Config::new("localhost", 1521, "FREEPDB1", "user", "password");
/// let conn = Connection::connect_with_config(config).await?;
///
/// // Execute a query
/// let result = conn.query("SELECT * FROM employees WHERE dept_id = :1", &[10.into()]).await?;
/// for row in &result.rows {
///     let name = row.get_by_name("name").and_then(|v| v.as_str()).unwrap_or("");
///     println!("Employee: {}", name);
/// }
///
/// // Execute DML with transaction
/// conn.execute("INSERT INTO logs (msg) VALUES (:1)", &["Hello".into()]).await?;
/// conn.commit().await?;
///
/// // Close the connection
/// conn.close().await?;
/// # Ok(())
/// # }
/// ```
///
/// # Thread Safety
///
/// `Connection` is `Send` and `Sync`, but operations are serialized internally
/// via a mutex. For parallel query execution, use multiple connections (e.g.,
/// via a connection pool).
pub struct Connection {
    inner: Arc<Mutex<ConnectionInner>>,
    config: Config,
    closed: AtomicBool,
    id: u32,
    /// Second handle on the socket for interrupting a running call without the
    /// connection lock (jnana patch). Only for plain TCP connections.
    break_handle: std::sync::OnceLock<BreakHandle>,
    /// A break went out since the last call began (jnana patch 46).
    break_sent: Arc<AtomicBool>,
    /// A break went out since the last statement began, so that its further
    /// fetches don't run on (jnana patch 46).
    stopped: Arc<AtomicBool>,
    /// TTC field version agreed with the server, copied from the capabilities
    /// after protocol negotiation so the synchronous response parsers can
    /// read it without the connection lock (jnana patch).
    ttc_field_version: AtomicU8,
    /// Cursor id from the most recent error-info message. A statement that
    /// fails on the server still holds a cursor, and the error is the only
    /// place its id is reported (jnana patch).
    last_cursor_id: AtomicU16,
    /// The last error-info message flagged "success with compilation
    /// errors" (warning flags 0x20, as python-oracledb reads it): a CREATE
    /// PROCEDURE … that compiled with errors (jnana patch 27).
    compile_warning: AtomicBool,
    /// The result sets the last execute returned with
    /// DBMS_SQL.RETURN_RESULT (jnana patch 34).
    implicit_results: std::sync::Mutex<Vec<ImplicitResult>>,
}

/// How long the server has to answer a break that reached it after the
/// call's answer, and how long when that call already met its marker.
const LEFTOVER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const LEFTOVER_AFTER_RESET: std::time::Duration = std::time::Duration::from_millis(200);

/// How long the first exchange after the urgent-data check may take before
/// the connection is made again without out-of-band breaks.
const OOB_CHECK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// The connect error that says the check of urgent data got nowhere.
const OOB_CHECK_UNANSWERED: &str = "the server didn't answer after the out-of-band check";

/// Interrupts the call running on a connection's socket, as python-oracledb's
/// `_break_external`: an urgent (out-of-band) byte where the server took the
/// check of it, and the in-band INTERRUPT marker (jnana patches 6 and 44).
/// The marker alone still goes where urgent data is lost on the way.
///
/// EXPERIMENTAL, behind Jnana's `control::oracle_break_trusted`.
///
/// - Verified: nothing yet against a live server. Earlier, against Oracle
///   Free 23ai without OOB offered, the server ignored the marker during
///   DBMS_SESSION.SLEEP, and with an urgent byte sent unasked the session
///   hung on its next call.
/// - The reset handshake is on the reading side: a call that receives the
///   server's BREAK marker sends RESET, reads until the server's RESET, then
///   returns the ORA-01013 data packet as the call's error, so the session
///   stays usable (`handle_marker_protocol`, as python-oracledb does).
/// - Not verified: that the server answers an in-band INTERRUPT with that
///   BREAK on every version. Jnana's live test
///   `oracle_break_interrupts_sleep_and_session_stays_usable` is evidence for
///   the server and configuration it runs against only; `ORACLE_BREAK_VERIFIED`
///   is set once it passes on every Oracle version and setup the flag covers.
#[derive(Debug)]
pub struct BreakHandle {
    socket: socket2::Socket,
    large_sdu: bool,
    oob: bool,
    sent: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
}

impl BreakHandle {
    /// The socket's descriptor (jnana patch), for reading its TCP state
    /// without reading from it. Valid while this handle is held.
    #[cfg(unix)]
    pub fn raw_fd(&self) -> i32 {
        std::os::fd::AsRawFd::as_raw_fd(&self.socket)
    }

    /// Asks the server to interrupt the current call. Harmless-ish when idle:
    /// the server then answers the next call with ORA-01013, so only send it
    /// while a call is in flight.
    pub fn send_break(&self) -> std::io::Result<()> {
        use std::io::Write as _;
        const MARKER_TYPE_INTERRUPT: u8 = 3;
        let len = PACKET_HEADER_SIZE + 3;
        let mut packet = Vec::with_capacity(len);
        if self.large_sdu {
            packet.extend_from_slice(&(len as u32).to_be_bytes());
        } else {
            packet.extend_from_slice(&(len as u16).to_be_bytes());
            packet.extend_from_slice(&[0, 0]);
        }
        packet.extend_from_slice(&[PacketType::Marker as u8, 0, 0, 0, 1, 0, MARKER_TYPE_INTERRUPT]);
        // Before anything goes: the next call looks for what is left of it.
        self.sent.store(true, Ordering::SeqCst);
        self.stopped.store(true, Ordering::SeqCst);
        if self.oob {
            send_urgent(&self.socket)?;
        }
        // The socket is in non-blocking mode (shared with tokio); the packet is
        // tiny, so retry briefly on WouldBlock.
        let mut written = 0;
        let mut spins = 0;
        while written < packet.len() {
            match (&self.socket).write(&packet[written..]) {
                Ok(n) => written += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && spins < 100 => {
                    spins += 1;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Shuts the socket down both ways (jnana patch): a close that cannot
    /// get the connection (a call still holds it) ends the transport anyway,
    /// and the call then fails.
    pub fn shutdown(&self) -> std::io::Result<()> {
        self.socket.shutdown(std::net::Shutdown::Both)
    }
}

/// Sends the one urgent byte of an out-of-band break (python-oracledb's
/// `send_oob_break`).
fn send_urgent(socket: &socket2::Socket) -> std::io::Result<()> {
    let mut spins = 0;
    loop {
        match socket.send_out_of_band(b"!") {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && spins < 100 => {
                spins += 1;
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(e) => return Err(e),
        }
    }
}

// Connection ID counter
static CONNECTION_ID_COUNTER: AtomicU32 = AtomicU32::new(1);

impl Connection {
    /// Create a new connection to an Oracle database
    ///
    /// # Arguments
    ///
    /// * `connect_string` - Connection string in EZConnect format (e.g., "host:port/service")
    /// * `username` - Database username
    /// * `password` - Database password
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let conn = Connection::connect("localhost:1521/ORCLPDB1", "scott", "tiger").await?;
    /// ```
    pub async fn connect(connect_string: &str, username: &str, password: &str) -> Result<Self> {
        let mut config: Config = connect_string.parse()?;
        config.username = username.to_string();
        config.set_password(password);
        Self::connect_with_config(config).await
    }

    /// Create a new connection using a [`Config`].
    ///
    /// This is the preferred way to create connections as it gives full control
    /// over connection parameters including TLS, timeouts, and statement caching.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use oracle_rs::{Config, Connection};
    ///
    /// # async fn example() -> oracle_rs::Result<()> {
    /// let config = Config::new("localhost", 1521, "FREEPDB1", "user", "password")
    ///     .with_statement_cache_size(50);
    ///
    /// let conn = Connection::connect_with_config(config).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn connect_with_config(config: Config) -> Result<Self> {
        // jnana patch: apply `Config::connect_timeout` to the whole connect
        // (TCP, TLS, handshake, authentication). It was only used by the
        // unused `transport::tcp` helper, so a server that accepted the
        // socket and then went quiet made this wait forever. A zero duration
        // disables the limit. On expiry the half-open connection is dropped.
        let limit = config.connect_timeout;
        let again = config.oob.then(|| config.clone().out_of_band(false));
        let attempt = |config: Config| async move {
            if limit.is_zero() {
                return Self::connect_unbounded(config).await;
            }
            match tokio::time::timeout(limit, Self::connect_unbounded(config)).await {
                Ok(result) => result,
                Err(_) => Err(Error::ConnectionTimeout(limit)),
            }
        };
        // jnana patch 46: urgent data that doesn't pass (a port forward that
        // drops it or puts it in the stream) leaves the server unable to read
        // what follows the check: connect again without it. Nothing has been
        // signed in yet, so no failed login is counted.
        match (attempt(config).await, again) {
            (Err(Error::Protocol(m)), Some(plain)) if m == OOB_CHECK_UNANSWERED => attempt(plain).await,
            (result, _) => result,
        }
    }

    /// jnana patch 48: connects, going where a REDIRECT sends it (a few
    /// hops, never the same one twice).
    async fn connect_unbounded(config: Config) -> Result<Self> {
        const MAX_REDIRECTS: usize = 4;
        let mut addresses = vec![(config.host.clone(), config.port)];
        let mut redirect: Option<String> = None;
        let mut seen: Vec<(Vec<(String, u16)>, String)> = Vec::new();
        loop {
            // jnana patch 49: what a redirect names, the caller's way there.
            let via = if seen.is_empty() { None } else { config.redirect_via.as_ref() };
            let (tcp_stream, host) = Self::reach(&addresses, !seen.is_empty(), via).await?;
            match Self::connect_over(config.clone(), tcp_stream, &host, redirect.clone()).await {
                Err(Error::ConnectionRedirect(data)) => {
                    let (address, connect_data) = data.split_once('\0').unwrap_or((data.as_str(), ""));
                    let next = redirect_addresses(address);
                    let Some((to_host, to_port)) = next.first().cloned() else {
                        return Err(Error::ConnectionRedirected {
                            address: format!("The listener redirected the connection to an address that can’t be read: {address}"),
                        });
                    };
                    if !config.follow_redirects {
                        return Err(Error::ConnectionRedirected {
                            address: format!(
                                "The listener sends the connection on to {to_host}:{to_port}, which the tunnel doesn’t forward"
                            ),
                        });
                    }
                    let connect_data = connect_data.trim_end_matches('\0').to_string();
                    let step = (next.clone(), connect_data.clone());
                    if seen.len() >= MAX_REDIRECTS || seen.contains(&step) {
                        return Err(Error::ConnectionRedirected {
                            address: format!("The listener keeps sending the connection on (last to {to_host}:{to_port}), so Jnana stopped."),
                        });
                    }
                    seen.push(step);
                    addresses = next;
                    redirect = Some(connect_data).filter(|d| !d.is_empty()).or(redirect);
                }
                other => return other,
            }
        }
    }

    /// The first of `addresses` that answers, and its host. `redirected`: a
    /// failure says where the listener sent the connection.
    async fn reach(addresses: &[(String, u16)], redirected: bool, via: Option<&Via>) -> Result<(TcpStream, String)> {
        let mut failed = None;
        let mut refused = None;
        for (host, port) in addresses {
            let connected = match via {
                Some(via) => match (via.0)(host.clone(), *port).await {
                    Ok(there) => TcpStream::connect(there).await,
                    Err(why) => {
                        refused = Some(format!("The listener sends the connection on to {host}:{port}. {why}"));
                        continue;
                    }
                },
                None => TcpStream::connect((host.as_str(), *port)).await,
            };
            match connected {
                Ok(stream) => return Ok((stream, host.clone())),
                Err(e) => failed = Some((host, *port, e)),
            }
        }
        match refused {
            Some(address) if failed.is_none() => return Err(Error::ConnectionRedirected { address }),
            _ => {}
        }
        match failed {
            Some((host, port, e)) if redirected => Err(Error::ConnectionRedirected {
                address: format!(
                    "The listener sends the connection on to {host}:{port}, which can’t be reached ({e}). Node and VIP names of a cluster often resolve only on the database’s network."
                ),
            }),
            Some((_, _, e)) => Err(e.into()),
            None => Err(Error::ConnectionClosed),
        }
    }

    async fn connect_over(config: Config, tcp_stream: TcpStream, host: &str, redirect: Option<String>) -> Result<Self> {
        let id = CONNECTION_ID_COUNTER.fetch_add(1, Ordering::Relaxed);

        // Set TCP options
        tcp_stream.set_nodelay(true)?;
        // jnana patch: TCP keep-alive. A firewall/VPN on the way to a
        // remote server silently dropped sessions idle for ~10 minutes; the
        // next call then hung until the OS gave up (~40 s, "Operation timed
        // out"). Probes keep the flow alive, also while a long query runs.
        // Probes every 5 s after `idle`, the socket closed after 3 missed: a
        // dead link is noticed within idle + 15 s, also mid-statement (not
        // the OS's 8-9 probes 15 s apart). Linux also bounds data the server
        // never acknowledges (TCP_USER_TIMEOUT).
        if let Some(idle) = config.tcp_keepalive {
            let interval = std::time::Duration::from_secs(5);
            let keepalive = socket2::TcpKeepalive::new().with_time(idle);
            #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "windows"))]
            let keepalive = keepalive.with_interval(interval);
            #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", target_os = "freebsd"))]
            let keepalive = keepalive.with_retries(3);
            let sock = socket2::SockRef::from(&tcp_stream);
            sock.set_tcp_keepalive(&keepalive)?;
            #[cfg(any(target_os = "linux", target_os = "android"))]
            sock.set_tcp_user_timeout(Some(idle + interval * 3))?;
        }

        // Wrap with TLS if configured
        let stream = if config.is_tls_enabled() {
            let tls_config = config.tls_config.as_ref()
                .cloned()
                .unwrap_or_else(TlsConfig::new);

            // The name checked is the profile's where it gives one, else the
            // host this socket went to.
            let tls_stream = connect_tls(tcp_stream, host, &tls_config).await?;
            OracleStream::Tls(tls_stream)
        } else {
            OracleStream::Plain(tcp_stream)
        };

        let mut inner = ConnectionInner::new_with_cache(config.stmtcachesize);
        inner.redirect_data = redirect;
        inner.stream = Some(stream);
        inner.state = ConnectionState::Connected;

        let conn = Connection {
            inner: Arc::new(Mutex::new(inner)),
            config,
            closed: AtomicBool::new(false),
            id,
            break_handle: std::sync::OnceLock::new(),
            break_sent: Default::default(),
            stopped: Default::default(),
            ttc_field_version: AtomicU8::new(crate::constants::ccap_value::FIELD_VERSION_MAX),
            last_cursor_id: AtomicU16::new(0),
            compile_warning: AtomicBool::new(false),
            implicit_results: Default::default(),
        };

        // Perform connection handshake
        conn.perform_handshake().await?;

        // jnana patch: keep a duplicate of the socket for send_break().
        {
            let inner = conn.inner.lock().await;
            if let Some(OracleStream::Plain(tcp)) = &inner.stream {
                if let Ok(socket) = socket2::SockRef::from(tcp).try_clone() {
                    let sent = conn.break_sent.clone();
                    let stopped = conn.stopped.clone();
                    let _ = conn.break_handle.set(BreakHandle { socket, large_sdu: inner.large_sdu, oob: inner.oob, sent, stopped });
                }
            }
        }

        Ok(conn)
    }

    /// A handle that can interrupt the call running on this connection without
    /// waiting for it; `None` for TLS connections (jnana patch).
    pub fn break_handle(&self) -> Option<&BreakHandle> {
        self.break_handle.get()
    }

    /// Whether the last call's response said "success with compilation
    /// errors" (a PL/SQL unit created with errors), and clears it (jnana
    /// patch 27).
    pub fn take_compile_warning(&self) -> bool {
        self.compile_warning.swap(false, Ordering::Relaxed)
    }

    /// The result sets the last execute returned with
    /// DBMS_SQL.RETURN_RESULT, and clears them (jnana patch 34): their
    /// columns and cursors, the rows still to be fetched
    /// ([`Self::fetch_implicit_result_with_size`]). The caller releases each
    /// cursor it does not fetch to the end ([`Self::release_cursor`]).
    pub fn take_implicit_results(&self) -> Vec<ImplicitResult> {
        self.implicit_results.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default()
    }

    /// Get the connection ID
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Check if the connection is closed
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// Mark the connection as closed
    ///
    /// This should be called when the underlying connection is detected as broken.
    /// Once marked closed, `is_closed()` returns true and operations will fail fast.
    pub fn mark_closed(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    /// Takes the connection for one exchange with the server (jnana patch
    /// 30): every call that sends a request holds it this way.
    async fn call(&self) -> Call<'_> {
        let inner = self.inner.lock().await;
        let mut call = Call { inner, closed: &self.closed };
        call.unanswered = false;
        // jnana patch 46: what is left of a break for the call before.
        if self.break_sent.swap(false, Ordering::SeqCst) {
            // Let go part-way, the connection is cut as any call's is.
            call.unanswered = true;
            match call.drop_late_break().await {
                Ok(()) => call.unanswered = false,
                Err(_) => {
                    call.cut();
                    self.closed.store(true, Ordering::Relaxed);
                }
            }
        }
        call.break_seen = false;
        call
    }

    /// Helper to mark connection as closed if the result is a connection error
    /// Queue the cursor of a finished statement for closing (jnana patch): any
    /// DML, DDL or PL/SQL statement, and a query whose rows all arrived with
    /// the execute. A query with rows left keeps its cursor for `fetch_more`.
    ///
    /// A statement the server rejected (even at parse) also holds a cursor;
    /// its id is the one in the error info that reported the failure.
    async fn release_finished_cursor(&self, result: &Result<QueryResult>, is_query: bool) {
        match result {
            Ok(r) if !is_query || !r.has_more_rows => {
                self.inner.lock().await.queue_cursor_close(r.cursor_id);
            }
            Err(Error::OracleError { .. }) => {
                let failed = self.last_cursor_id.swap(0, Ordering::Relaxed);
                self.inner.lock().await.queue_cursor_close(failed);
            }
            _ => {}
        }
    }

    fn handle_result<T>(&self, result: Result<T>) -> Result<T> {
        if let Err(ref e) = result {
            if e.is_connection_error() {
                self.mark_closed();
            }
        }
        result
    }

    /// Get server information
    pub async fn server_info(&self) -> ServerInfo {
        let inner = self.inner.lock().await;
        inner.server_info.clone()
    }

    /// Get the current connection state
    pub async fn state(&self) -> ConnectionState {
        let inner = self.inner.lock().await;
        inner.state
    }

    /// Perform the connection handshake
    async fn perform_handshake(&self) -> Result<()> {
        // Step 1: Send CONNECT packet and parse ACCEPT response
        self.send_connect_packet().await?;

        // Step 2: OOB check, when both sides take urgent data and the server
        // asks for it (jnana patch 46). The server answers nothing to it: the
        // next exchange answering is what says it passed.
        let check = {
            let inner = self.inner.lock().await;
            inner.oob && inner.oob_check
        };
        if check {
            self.send_oob_check().await?;
        }

        // Step 3: Protocol negotiation
        if check {
            match tokio::time::timeout(OOB_CHECK_WAIT, self.negotiate_protocol()).await {
                Ok(Ok(())) => {}
                _ => return Err(Error::Protocol(OOB_CHECK_UNANSWERED.to_string())),
            }
        } else {
            self.negotiate_protocol().await?;
        }

        // Step 4: Data types negotiation
        self.negotiate_data_types().await?;

        // Step 5: Authentication
        self.authenticate().await?;

        Ok(())
    }

    /// The check of urgent data, as python-oracledb's `_connect_phase_two`:
    /// one urgent byte, then a RESET marker. No answer comes for it.
    async fn send_oob_check(&self) -> Result<()> {
        let mut inner = self.inner.lock().await;
        let Some(OracleStream::Plain(tcp)) = &inner.stream else { return Ok(()) };
        send_urgent(&socket2::SockRef::from(tcp))?;
        inner.send_marker(crate::constants::MarkerType::Reset as u8).await
    }

    /// Send the initial CONNECT packet
    async fn send_connect_packet(&self) -> Result<()> {
        let mut inner = self.inner.lock().await;

        // Build connect packet using ConnectMessage for proper packet format
        let mut connect_msg = ConnectMessage::from_config(&self.config);
        // jnana patch 48: after a REDIRECT, its connect data.
        let redirected = inner.redirect_data.clone();
        if let Some(data) = &redirected {
            connect_msg.connect_data = data.clone();
        }
        let (mut connect_packet, continuation) = connect_msg.build_with_continuation()?;
        if redirected.is_some() {
            // TNS_PACKET_FLAG_REDIRECT, in the header's flags byte.
            let mut flagged = connect_packet.to_vec();
            flagged[5] |= 0x04;
            connect_packet = flagged.into();
        }

        // Send the CONNECT packet
        inner.send(&connect_packet).await?;

        // If we have a continuation DATA packet (for large connect strings), send it
        if let Some(ref data_packet) = continuation {
            inner.send(data_packet).await?;
        }

        const MAX_RESENDS: u8 = 3;
        let mut resend_count: u8 = 0;

        loop {
            // Wait for response
            let response = inner.receive().await?;

            // Parse response packet type
            if response.len() < PACKET_HEADER_SIZE {
                return Err(Error::PacketTooShort {
                    expected: PACKET_HEADER_SIZE,
                    actual: response.len(),
                });
            }

            let packet_type = response[4];

            match packet_type {
                2 => {
                    // ACCEPT - parse the accept message to get protocol version and capabilities
                    let packet = Packet::from_bytes(response)?;
                    let accept = AcceptMessage::parse(&packet)?;

                    // Set large_sdu mode if protocol version >= 315
                    inner.large_sdu = accept.uses_large_sdu();

                    // Update server info
                    inner.server_info.protocol_version = accept.protocol_version;
                    inner.server_info.supports_oob = accept.supports_oob;
                    inner.oob = connect_msg.supports_oob && accept.supports_oob;
                    inner.oob_check = accept.supports_oob_check;
                    inner.sdu_size = accept.sdu.min(65535) as u16;

                    inner.state = ConnectionState::Connected;
                    return Ok(());
                }
                4 => {
                    // REFUSE. jnana patch: report the listener's reason (e.g.
                    // ERR=12514, unknown service) instead of a bare
                    // "Connection refused by server" with no code.
                    let packet = Packet::from_bytes(response)?;
                    let refuse = crate::messages::RefuseMessage::parse(&packet)?;
                    let target = match &self.config.service {
                        ServiceMethod::ServiceName(name) => name.as_str(),
                        ServiceMethod::Sid(sid) => sid.as_str(),
                    };
                    return Err(refuse.into_error(Some(target)));
                }
                5 => {
                    // jnana patch 48: REDIRECT, as python-oracledb's
                    // `_connect_phase_one`: two bytes of length, then the
                    // address and the connect data, NUL between them, in
                    // this packet or the next.
                    let mut data = response[PACKET_HEADER_SIZE..].to_vec();
                    if data.len() < 2 {
                        return Err(Error::ProtocolError("a REDIRECT without its length".to_string()));
                    }
                    let length = u16::from_be_bytes([data[0], data[1]]) as usize;
                    data.drain(..2);
                    while data.len() < length {
                        let next = inner.receive().await?;
                        // A DATA packet's two flag bytes aren't the redirect's.
                        let skip = if next.get(4) == Some(&(PacketType::Data as u8)) { 2 } else { 0 };
                        let body = next.get(PACKET_HEADER_SIZE + skip..).unwrap_or_default();
                        if body.is_empty() {
                            return Err(Error::ProtocolError("a REDIRECT cut short".to_string()));
                        }
                        data.extend_from_slice(body);
                    }
                    data.truncate(length);
                    return Err(Error::ConnectionRedirect(String::from_utf8_lossy(&data).into_owned()));
                }
                11 => {
                    // RESEND - server requests retransmission of the connect packet
                    resend_count += 1;
                    if resend_count > MAX_RESENDS {
                        return Err(Error::ProtocolError(
                            "Server requested too many resends during connect".to_string(),
                        ));
                    }
                    inner.send(&connect_packet).await?;
                    if let Some(ref data_packet) = continuation {
                        inner.send(data_packet).await?;
                    }
                }
                _ => {
                    return Err(Error::ProtocolError(format!(
                        "Unexpected packet type during connect: {}",
                        packet_type,
                    )));
                }
            }
        }
    }

    /// Negotiate protocol version and capabilities
    async fn negotiate_protocol(&self) -> Result<()> {
        use crate::messages::ProtocolMessage;

        let mut inner = self.inner.lock().await;
        let large_sdu = inner.large_sdu;


        // Build protocol request (includes header)
        let protocol_msg = ProtocolMessage::new();
        let packet = protocol_msg.build_request(large_sdu)?;
        inner.send(&packet).await?;

        // Receive response
        let response = inner.receive().await?;

        // Validate packet type (at offset 4 for both SDU modes)
        if response.len() <= 4 || response[4] != PacketType::Data as u8 {
            return Err(Error::ProtocolError("Protocol negotiation failed".to_string()));
        }

        // Parse the Protocol response to extract server capabilities
        // The payload starts after the 8-byte header
        let payload = &response[PACKET_HEADER_SIZE..];
        let mut protocol_msg = ProtocolMessage::new();
        protocol_msg.parse_response(payload, &mut inner.capabilities)?;
        // jnana patch: remember the agreed field version for the parsers.
        self.ttc_field_version.store(inner.capabilities.ttc_field_version, Ordering::Relaxed);

        // Update server info with banner
        if let Some(banner) = &protocol_msg.server_banner {
            inner.server_info.banner = banner.clone();
        }

        inner.state = ConnectionState::ProtocolNegotiated;
        Ok(())
    }

    /// Negotiate data types
    async fn negotiate_data_types(&self) -> Result<()> {
        use crate::messages::DataTypesMessage;

        let mut inner = self.inner.lock().await;
        let large_sdu = inner.large_sdu;


        // Build data types request using DataTypesMessage (includes all ~320 data types)
        let data_types_msg = DataTypesMessage::new();
        let packet = data_types_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&packet).await?;

        // Receive response
        let response = inner.receive().await?;

        // Basic validation - packet type is at offset 4 regardless of large_sdu
        if response.len() > 4 && response[4] == PacketType::Data as u8 {
            inner.state = ConnectionState::DataTypesNegotiated;
            Ok(())
        } else {
            Err(Error::ProtocolError("Data types negotiation failed".to_string()))
        }
    }

    /// jnana patch 47: the server's error that a sign-in answer's payload
    /// (data flags, then messages) carries; a warning before it (the
    /// password expires soon) is none.
    fn auth_error(&self, payload: &[u8]) -> Option<Error> {
        let mut buf = ReadBuffer::from_slice(payload);
        buf.skip(2).ok()?;
        let mut kind = buf.read_u8().ok()?;
        while kind != MessageType::Error as u8 {
            read_aside(kind, &mut buf).ok()?;
            kind = buf.read_u8().ok()?;
        }
        let (code, message, _) = self.parse_error_info(&mut buf).ok()?;
        (code != 0).then(|| Error::oracle(code, message.unwrap_or_default()))
    }

    /// jnana patch 47: the error behind a MARKER during sign-in, as
    /// python-oracledb reads it: RESET both ways, then the error packet.
    async fn auth_rejection(&self, inner: &mut ConnectionInner, marker: &[u8]) -> Error {
        let no_details = || Error::AuthenticationFailed("Server sent MARKER - authentication rejected".to_string());
        match inner.handle_marker_reset(marker).await {
            Ok(packet) if packet.len() > PACKET_HEADER_SIZE => self.auth_error(&packet[PACKET_HEADER_SIZE..]).unwrap_or_else(no_details),
            _ => no_details(),
        }
    }

    /// Perform authentication
    async fn authenticate(&self) -> Result<()> {

        let service_name = match &self.config.service {
            ServiceMethod::ServiceName(name) => name.clone(),
            ServiceMethod::Sid(sid) => sid.clone(),
        };

        // jnana patch: `proxy[target]` logs in as `proxy` and connects into
        // `target` (proxy authentication), as in SQL*Plus.
        let (login, proxy_target) = AuthMessage::split_proxy_user(&self.config.username);
        let mut auth = AuthMessage::new(login, self.config.password().as_bytes(), &service_name)
            .with_proxy_user(proxy_target);
        // jnana patch: SYSDBA sign-in (the flag existed but was never set).
        if self.config.sysdba {
            auth = auth.with_sysdba();
        }

        // Phase one: send username and session info
        {
            let mut inner = self.inner.lock().await;
            let large_sdu = inner.large_sdu;
            let request = auth.build_request(&inner.capabilities, large_sdu)?;
            inner.send(&request).await?;

            let response = inner.receive().await?;
            if response.len() <= PACKET_HEADER_SIZE {
                return Err(Error::Protocol("Empty auth response".to_string()));
            }

            // jnana patch 47: a refusal (a locked account, no free session)
            // may come already here, as an error or behind a MARKER.
            if response[4] == PacketType::Marker as u8 {
                return Err(self.auth_rejection(&mut inner, &response).await);
            }
            if let Some(refused) = self.auth_error(&response[PACKET_HEADER_SIZE..]) {
                return Err(refused);
            }

            auth.parse_response(&response[PACKET_HEADER_SIZE..])?;
        }

        // Phase two: send encrypted password
        if auth.phase() == AuthPhase::Two {
            let mut inner = self.inner.lock().await;
            let large_sdu = inner.large_sdu;
            let request = auth.build_request(&inner.capabilities, large_sdu)?;
            inner.send(&request).await?;

            let response = inner.receive().await?;
            if response.len() <= PACKET_HEADER_SIZE {
                return Err(Error::Protocol("Empty auth phase two response".to_string()));
            }

            // Check for error message type or marker
            // jnana patch 47: the MARKER says only that there is an error;
            // which one (28000, 28001, 2391, 01017…) follows the RESET.
            if response[4] == PacketType::Marker as u8 {
                return Err(self.auth_rejection(&mut inner, &response).await);
            }
            if let Some(refused) = self.auth_error(&response[PACKET_HEADER_SIZE..]) {
                return Err(refused);
            }

            auth.parse_response(&response[PACKET_HEADER_SIZE..])?;
        }

        // Verify authentication completed
        if !auth.is_complete() {
            return Err(Error::AuthenticationFailed(
                "Authentication did not complete".to_string(),
            ));
        }

        // Store combo key for later use (encrypted data)
        let mut inner = self.inner.lock().await;
        if let Some(combo_key) = auth.combo_key() {
            inner.capabilities.combo_key = Some(combo_key.to_vec());
        }
        // Auth used sequence numbers 1 and 2, set to 2 so next is 3
        inner.sequence_number = 2;
        inner.state = ConnectionState::Ready;

        Ok(())
    }

    /// Execute a SQL statement and return the result
    ///
    /// # Arguments
    ///
    /// * `sql` - SQL statement to execute
    /// * `params` - Bind parameters (use `Value::Integer`, `Value::String`, etc.)
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use oracle_rs::Value;
    ///
    /// // Query with bind parameters
    /// let result = conn.execute(
    ///     "SELECT * FROM employees WHERE department_id = :1",
    ///     &[Value::Integer(10)]
    /// ).await?;
    ///
    /// // DML with bind parameters
    /// let result = conn.execute(
    ///     "UPDATE employees SET salary = :1 WHERE employee_id = :2",
    ///     &[Value::Integer(50000), Value::Integer(100)]
    /// ).await?;
    /// println!("Rows affected: {}", result.rows_affected);
    /// ```
    pub async fn execute(&self, sql: &str, params: &[Value]) -> Result<QueryResult> {
        self.ensure_ready().await?;

        // Check statement cache for existing prepared statement
        let (statement, from_cache) = {
            let mut inner = self.inner.lock().await;
            if let Some(ref mut cache) = inner.statement_cache {
                if let Some(cached_stmt) = cache.get(sql) {
                    tracing::trace!(sql = sql, cursor_id = cached_stmt.cursor_id(), "Using cached statement (execute)");
                    (cached_stmt, true)
                } else {
                    (Statement::new(sql), false)
                }
            } else {
                (Statement::new(sql), false)
            }
        };

        self.last_cursor_id.store(0, Ordering::Relaxed); // jnana patch: no stale id
        self.stopped.store(false, Ordering::SeqCst); // jnana patch 46
        let result = match statement.statement_type() {
            StatementType::Query => self.execute_query_with_params(&statement, params).await,
            _ => self.execute_dml_with_params(&statement, params).await,
        };
        self.release_finished_cursor(&result, statement.statement_type() == StatementType::Query).await;

        // Return statement to cache or cache it for the first time
        match &result {
            Ok(query_result) => {
                let mut inner = self.inner.lock().await;
                if let Some(ref mut cache) = inner.statement_cache {
                    let should_close_cursor = if statement.statement_type() == StatementType::Query {
                        !query_result.has_more_rows
                    } else {
                        true // DML/DDL/PL-SQL: always close
                    };

                    if from_cache {
                        cache.return_statement(sql);
                        if should_close_cursor {
                            cache.mark_cursor_closed(sql);
                        }
                    } else if query_result.cursor_id > 0 && !statement.is_ddl() {
                        let mut stmt_to_cache = statement.clone();
                        stmt_to_cache.set_cursor_id(query_result.cursor_id);
                        stmt_to_cache.set_executed(true);
                        cache.put(sql.to_string(), stmt_to_cache);
                        if should_close_cursor {
                            cache.mark_cursor_closed(sql);
                        }
                    }
                }
            }
            Err(_) => {
                if from_cache {
                    let mut inner = self.inner.lock().await;
                    if let Some(ref mut cache) = inner.statement_cache {
                        cache.return_statement(sql);
                        cache.mark_cursor_closed(sql);
                    }
                }
            }
        }

        result
    }

    /// Execute a query and return rows
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use oracle_rs::Value;
    ///
    /// let result = conn.query(
    ///     "SELECT * FROM employees WHERE salary > :1",
    ///     &[Value::Integer(50000)]
    /// ).await?;
    /// ```
    pub async fn query(&self, sql: &str, params: &[Value]) -> Result<QueryResult> {
        self.ensure_ready().await?;

        // Check statement cache for existing prepared statement
        let (statement, from_cache) = {
            let mut inner = self.inner.lock().await;
            if let Some(ref mut cache) = inner.statement_cache {
                if let Some(cached_stmt) = cache.get(sql) {
                    tracing::trace!(sql = sql, cursor_id = cached_stmt.cursor_id(), "Using cached statement");
                    (cached_stmt, true)
                } else {
                    (Statement::new(sql), false)
                }
            } else {
                (Statement::new(sql), false)
            }
        };

        // If using cached statement, save the columns (Oracle won't resend on reexecute)
        let cached_columns = if from_cache {
            Some(statement.columns().to_vec())
        } else {
            None
        };

        self.last_cursor_id.store(0, Ordering::Relaxed); // jnana patch: no stale id
        self.stopped.store(false, Ordering::SeqCst); // jnana patch 46
        let mut result = self.execute_query_with_params(&statement, params).await;
        self.release_finished_cursor(&result, true).await;

        // For cached statements, restore columns if Oracle didn't send them
        if let (Ok(ref mut query_result), Some(columns)) = (&mut result, cached_columns) {
            if query_result.columns.is_empty() && !columns.is_empty() {
                query_result.columns = columns;
            }
        }

        // Return statement to cache or cache it for the first time
        match &result {
            Ok(query_result) => {
                let mut inner = self.inner.lock().await;
                if let Some(ref mut cache) = inner.statement_cache {
                    if from_cache {
                        cache.return_statement(sql);
                        if !query_result.has_more_rows {
                            cache.mark_cursor_closed(sql);
                        }
                    } else if query_result.cursor_id > 0 && !statement.is_ddl() {
                        let mut stmt_to_cache = statement.clone();
                        stmt_to_cache.set_cursor_id(query_result.cursor_id);
                        stmt_to_cache.set_executed(true);
                        stmt_to_cache.set_columns(query_result.columns.clone());
                        cache.put(sql.to_string(), stmt_to_cache);
                        if !query_result.has_more_rows {
                            cache.mark_cursor_closed(sql);
                        }
                    }
                }
            }
            Err(_) => {
                if from_cache {
                    let mut inner = self.inner.lock().await;
                    if let Some(ref mut cache) = inner.statement_cache {
                        cache.return_statement(sql);
                        cache.mark_cursor_closed(sql);
                    }
                }
            }
        }

        self.handle_result(result)
    }

    /// Execute DML (INSERT, UPDATE, DELETE) and return rows affected
    pub async fn execute_dml_sql(&self, sql: &str, params: &[Value]) -> Result<u64> {
        self.ensure_ready().await?;

        // Check statement cache for existing prepared statement
        let (statement, from_cache) = {
            let mut inner = self.inner.lock().await;
            if let Some(ref mut cache) = inner.statement_cache {
                if let Some(cached_stmt) = cache.get(sql) {
                    tracing::trace!(sql = sql, cursor_id = cached_stmt.cursor_id(), "Using cached DML statement");
                    (cached_stmt, true)
                } else {
                    (Statement::new(sql), false)
                }
            } else {
                (Statement::new(sql), false)
            }
        };

        self.last_cursor_id.store(0, Ordering::Relaxed); // jnana patch: no stale id
        let result = self.execute_dml_with_params(&statement, params).await;
        self.release_finished_cursor(&result, false).await;

        // Return statement to cache or cache it for the first time
        // DML cursors are always closed after execution (no fetch phase)
        match &result {
            Ok(query_result) => {
                let mut inner = self.inner.lock().await;
                if let Some(ref mut cache) = inner.statement_cache {
                    if from_cache {
                        cache.return_statement(sql);
                        cache.mark_cursor_closed(sql);
                    } else if query_result.cursor_id > 0 && !statement.is_ddl() {
                        let mut stmt_to_cache = statement.clone();
                        stmt_to_cache.set_cursor_id(query_result.cursor_id);
                        stmt_to_cache.set_executed(true);
                        cache.put(sql.to_string(), stmt_to_cache);
                        cache.mark_cursor_closed(sql);
                    }
                }
            }
            Err(_) => {
                if from_cache {
                    let mut inner = self.inner.lock().await;
                    if let Some(ref mut cache) = inner.statement_cache {
                        cache.return_statement(sql);
                        cache.mark_cursor_closed(sql);
                    }
                }
            }
        }

        self.handle_result(result).map(|r| r.rows_affected)
    }

    /// Execute a PL/SQL block with IN/OUT/INOUT parameters
    ///
    /// This method allows execution of PL/SQL anonymous blocks or procedure calls
    /// that have OUT or IN OUT parameters. The `params` slice specifies the direction
    /// and type of each bind parameter.
    ///
    /// # Arguments
    ///
    /// * `sql` - The PL/SQL block or procedure call
    /// * `params` - The bind parameters with direction information
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use oracle_rs::{Connection, BindParam, OracleType, Value};
    ///
    /// // Call a procedure with IN and OUT parameters
    /// let result = conn.execute_plsql(
    ///     "BEGIN get_employee_name(:1, :2); END;",
    ///     &[
    ///         BindParam::input(Value::Integer(100)),           // IN: employee_id
    ///         BindParam::output(OracleType::Varchar, 100),     // OUT: employee_name
    ///     ]
    /// ).await?;
    ///
    /// // Get the OUT parameter value
    /// let name = result.get_string(0).unwrap_or("Unknown");
    /// println!("Employee name: {}", name);
    /// ```
    ///
    /// # REF CURSOR Example
    ///
    /// ```rust,ignore
    /// use oracle_rs::{Connection, BindParam, Value};
    ///
    /// // Call a procedure that returns a REF CURSOR
    /// let result = conn.execute_plsql(
    ///     "BEGIN OPEN :1 FOR SELECT * FROM employees; END;",
    ///     &[BindParam::output_cursor()]
    /// ).await?;
    ///
    /// // Get the cursor ID and fetch rows
    /// if let Some(cursor_id) = result.get_cursor_id(0) {
    ///     let rows = conn.fetch_cursor(cursor_id, 100).await?;
    ///     for row in rows {
    ///         println!("{:?}", row);
    ///     }
    /// }
    /// ```
    pub async fn execute_plsql(&self, sql: &str, params: &[BindParam]) -> Result<PlsqlResult> {
        self.ensure_ready().await?;
        self.stopped.store(false, Ordering::SeqCst); // jnana patch 46

        let statement = Statement::new(sql);

        // Build values for bind parameters
        // IN params: use provided value or Null
        // OUT params: use placeholder value (required for metadata, server ignores actual value)
        // INOUT params: use provided value or Null
        let bind_values: Vec<Value> = params
            .iter()
            .map(|p| {
                if p.direction == BindDirection::Output {
                    // OUT params get a placeholder based on their type
                    // Oracle still needs a value sent in the request (even though it's ignored)
                    p.placeholder_value()
                } else {
                    // IN and INOUT params use the provided value or Null
                    p.value.clone().unwrap_or(Value::Null)
                }
            })
            .collect();

        // Build bind metadata for proper buffer sizes
        // For OUTPUT params, use the user-specified buffer_size
        // For INPUT params, derive buffer_size from the actual value
        let bind_metadata: Vec<crate::messages::BindMetadata> = params
            .iter()
            .zip(bind_values.iter())
            .map(|(p, v)| {
                let buffer_size = if p.buffer_size > 0 {
                    p.buffer_size
                } else {
                    // Derive from value
                    match v {
                        Value::String(s) => std::cmp::max(s.len() as u32, 1),
                        Value::Bytes(b) => std::cmp::max(b.len() as u32, 1),
                        Value::Integer(_) | Value::Number(_) => 22, // Oracle NUMBER max size
                        Value::Float(_) => 8, // BINARY_DOUBLE
                        Value::Boolean(_) => 1,
                        Value::Timestamp(_) => 13,
                        Value::Date(_) => 7,
                        Value::RowId(_) => 18,
                        _ => 100, // Default fallback
                    }
                };
                crate::messages::BindMetadata {
                    oracle_type: p.oracle_type,
                    buffer_size,
                }
            })
            .collect();

        // Create execute message with PL/SQL options
        let options = ExecuteOptions::for_plsql();
        let mut execute_msg = ExecuteMessage::new(&statement, options);
        execute_msg.set_bind_values(bind_values);
        execute_msg.set_bind_metadata(bind_metadata);

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let seq_num = inner.next_sequence_number();
        execute_msg.set_sequence_number(seq_num);
        let request = execute_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty PL/SQL response".to_string()));
        }

        // Check for MARKER packet (indicates error - requires reset protocol)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            // Handle marker reset protocol and get the error packet
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            // Parse error response to extract the actual Oracle error
            let parsed = self.parse_error_response(payload);
            let _: QueryResult = inner.answered(parsed)?;
            return Err(Error::Protocol("PL/SQL execution failed".to_string()));
        }

        // Parse the PL/SQL response. jnana patch: a response larger than one
        // packet (OUT values of more than ~8 kB at the default SDU) used to
        // fail with "buffer underflow"; the next packets are now read (their
        // data flags dropped) until the response parses.
        // Only after a full packet: a short one ends the response, so an
        // underflow then is a parse error, not a reason to wait for more.
        let caps = inner.capabilities.clone();
        let mut payload = response[PACKET_HEADER_SIZE..].to_vec();
        let mut last_len = response.len();
        loop {
            match self.parse_plsql_response(&payload, &caps, params) {
                Err(Error::BufferUnderflow { .. }) if last_len + 64 >= inner.sdu_size as usize => {
                    let more = inner.receive().await?;
                    last_len = more.len();
                    if more.len() < PACKET_HEADER_SIZE + 2 || more[4] != PacketType::Data as u8 {
                        return Err(Error::Protocol("the PL/SQL response broke off".to_string()));
                    }
                    payload.extend_from_slice(&more[PACKET_HEADER_SIZE + 2..]);
                }
                r => return inner.answered(r),
            }
        }
    }

    /// Execute a batch of DML statements with multiple rows of bind values
    ///
    /// This method efficiently executes the same SQL statement multiple times
    /// with different bind values (executemany pattern).
    ///
    /// # Arguments
    ///
    /// * `batch` - The batch containing SQL and rows of bind values
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use oracle_rs::{Connection, BatchBuilder, Value};
    ///
    /// let batch = BatchBuilder::new("INSERT INTO users (id, name) VALUES (:1, :2)")
    ///     .add_row(vec![Value::Integer(1), Value::String("Alice".to_string())])
    ///     .add_row(vec![Value::Integer(2), Value::String("Bob".to_string())])
    ///     .with_row_counts()
    ///     .build();
    ///
    /// let result = conn.execute_batch(&batch).await?;
    /// println!("Total rows affected: {}", result.total_rows_affected);
    /// ```
    pub async fn execute_batch(&self, batch: &BatchBinds) -> Result<BatchResult> {
        self.ensure_ready().await?;
        self.stopped.store(false, Ordering::SeqCst); // jnana patch 46

        // Validate the batch
        batch.validate()?;

        if batch.rows.is_empty() {
            return Ok(BatchResult::new());
        }

        // Build execute options for batch DML
        let mut options = ExecuteOptions::for_dml(batch.options.auto_commit);
        options.num_execs = batch.rows.len() as u32;
        options.batch_errors = batch.options.batch_errors;
        options.dml_row_counts = batch.options.array_dml_row_counts;

        // Create execute message with batch bind values
        let mut execute_msg = ExecuteMessage::new(&batch.statement, options);
        execute_msg.set_batch_bind_values(batch.rows.clone());

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let seq_num = inner.next_sequence_number();
        execute_msg.set_sequence_number(seq_num);
        let request = execute_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive response
        let mut response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty batch response".to_string()));
        }

        // Check packet type - handle MARKER packets
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            // Handle BREAK/RESET protocol same as regular DML
            response = self.handle_marker_protocol(&mut inner, response).await?;
        }

        // Parse the batch response
        let payload = &response[PACKET_HEADER_SIZE..];
        let parsed = self.parse_batch_response(payload, batch.rows.len(), batch.options.array_dml_row_counts);
        inner.answered(parsed)
    }

    /// Handle MARKER packet protocol (BREAK/RESET)
    async fn handle_marker_protocol(
        &self,
        inner: &mut ConnectionInner,
        initial_response: Bytes,
    ) -> Result<Bytes> {
        // Extract marker type from packet
        let marker_type = if initial_response.len() >= PACKET_HEADER_SIZE + 3 {
            initial_response[PACKET_HEADER_SIZE + 2]
        } else {
            1 // Assume BREAK
        };

        if marker_type == 1 {
            inner.break_seen = true;
            // BREAK marker - send RESET and wait for response
            self.send_marker(inner, 2).await?;

            // Wait for RESET marker back
            loop {
                match inner.receive().await {
                    Ok(pkt) => {
                        if pkt.len() < PACKET_HEADER_SIZE + 1 {
                            break;
                        }
                        let pkt_type = pkt[4];
                        if pkt_type == PacketType::Marker as u8 {
                            if pkt.len() >= PACKET_HEADER_SIZE + 3 {
                                let mk_type = pkt[PACKET_HEADER_SIZE + 2];
                                if mk_type == 2 {
                                    // Got RESET marker, break out
                                    break;
                                }
                            }
                        } else if pkt_type == PacketType::Data as u8 {
                            // Got DATA packet - return it as the response
                            return Ok(pkt);
                        } else {
                            break;
                        }
                    }
                    Err(e) => {
                        inner.state = ConnectionState::Closed;
                        return Err(e);
                    }
                }
            }

            // After RESET, continue receiving until we get DATA packet
            loop {
                match inner.receive().await {
                    Ok(pkt) => {
                        let pkt_type = pkt[4];
                        if pkt_type == PacketType::Marker as u8 {
                            continue;
                        } else if pkt_type == PacketType::Data as u8 {
                            return Ok(pkt);
                        } else {
                            return Err(Error::Protocol(format!(
                                "Unexpected packet type {} after reset",
                                pkt_type
                            )));
                        }
                    }
                    Err(e) => {
                        inner.state = ConnectionState::Closed;
                        return Err(e);
                    }
                }
            }
        }

        Ok(initial_response)
    }

    /// Parse batch execution response
    fn parse_batch_response(
        &self,
        payload: &[u8],
        batch_size: usize,
        want_row_counts: bool,
    ) -> Result<BatchResult> {
        if payload.len() < 3 {
            return Err(Error::Protocol("Batch response too short".to_string()));
        }

        let mut buf = ReadBuffer::from_slice(payload);

        // Skip data flags
        buf.skip(2)?;

        let mut rows_affected: u64 = 0;
        let mut row_counts: Option<Vec<u64>> = None;
        let mut end_of_response = false;

        // Process messages until end_of_response or out of data
        while !end_of_response && buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // Error (4) - may contain error or success info
                x if x == MessageType::Error as u8 => {
                    let (error_code, error_msg, _cid, row_count) = self.parse_error_info_with_rowcount(&mut buf)?;
                    rows_affected = row_count;
                    if error_code != 0 && error_code != 1403 {
                        return Err(Error::OracleError {
                            code: error_code,
                            message: error_msg.unwrap_or_default(),
                        });
                    }
                }

                // Parameter (8) - return parameters (may contain row counts)
                x if x == MessageType::Parameter as u8 => {
                    if let Some(counts) = self.parse_return_parameters_internal(&mut buf, want_row_counts)? {
                        row_counts = Some(counts);
                    }
                }

                // BitVector (21)
                21 => {
                    let _num_columns_sent = buf.read_ub2()?;
                    if buf.remaining() > 0 {
                        let _byte = buf.read_u8()?;
                    }
                }

                other => {
                    if read_aside(other, &mut buf)? == Aside::End {
                        end_of_response = true;
                    }
                }
            }
        }

        let mut result = BatchResult::new();
        result.total_rows_affected = rows_affected;
        result.success_count = batch_size;
        result.row_counts = row_counts;

        Ok(result)
    }

    /// Fetch more rows from an open cursor
    ///
    /// This method is used when a query result has `has_more_rows == true`
    /// to retrieve additional rows from the server.
    ///
    /// # Arguments
    ///
    /// * `cursor_id` - The cursor ID from a previous query result
    /// * `columns` - Column information from the original query
    /// * `fetch_size` - Number of rows to fetch
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let mut result = conn.query("SELECT * FROM large_table", &[]).await?;
    /// let mut all_rows = result.rows.clone();
    ///
    /// while result.has_more_rows {
    ///     result = conn.fetch_more(result.cursor_id, &result.columns, 100).await?;
    ///     all_rows.extend(result.rows);
    /// }
    /// ```
    pub async fn fetch_more(
        &self,
        cursor_id: u16,
        columns: &[ColumnInfo],
        fetch_size: u32,
    ) -> Result<QueryResult> {
        self.ensure_ready().await?;

        // Build fetch message
        let fetch_msg = FetchMessage::new(cursor_id, fetch_size);

        let mut inner = self.call().await;
        // jnana patch 46: a break that landed between two batches was thrown
        // away with what it left; the statement is still stopped.
        if self.stopped.load(Ordering::SeqCst) {
            inner.queue_cursor_close(cursor_id);
            return Err(Error::OracleError {
                code: 1013,
                message: "ORA-01013: user requested cancel of current operation".to_string(),
            });
        }
        let seq_num = inner.next_sequence_number();
        let large_sdu = inner.large_sdu;
        let request = fetch_msg.build_request_with(&inner.capabilities, seq_num, large_sdu)?; // jnana patch
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty fetch response".to_string()));
        }

        // jnana patch: a fetch of many rows spans several packets and the server
        // does not flag the last one, so read more until the response parses.
        // jnana patch 29: a cancel (or a server error) between or during
        // fetches answers with a MARKER; run the reset handshake and read the
        // error, or the session is left out of step and the next call hangs.
        if response[4] == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            inner.queue_cursor_close(cursor_id);
            let parsed = self.parse_error_response(&error_response[PACKET_HEADER_SIZE..]);
            return inner.answered(parsed);
        }
        let caps = inner.capabilities.clone();
        let mut response = response.to_vec();
        let previous_row = inner.last_rows.get(&cursor_id).cloned();
        let outcome = loop {
            match self.parse_fetch_response(&response[PACKET_HEADER_SIZE..], columns, &caps, previous_row.clone()) {
                Err(Error::BufferUnderflow { .. }) => {
                    if let Some(marker) = inner.append_next_packet_or_marker(&mut response).await? {
                        let error_response = inner.handle_marker_reset(&marker).await?;
                        inner.queue_cursor_close(cursor_id);
                        let parsed = self.parse_error_response(&error_response[PACKET_HEADER_SIZE..]);
                        return inner.answered(parsed);
                    }
                }
                other => break other,
            }
        };
        // jnana patch: the cursor is finished with once it is exhausted or a
        // fetch failed on the server; close it with the next request.
        match &outcome {
            Ok(result) if !result.has_more_rows => inner.queue_cursor_close(cursor_id),
            Ok(result) => {
                if let Some(last) = result.rows.last() {
                    inner.last_rows.insert(cursor_id, last.values().to_vec());
                }
            }
            Err(Error::OracleError { .. }) => inner.queue_cursor_close(cursor_id),
            _ => {}
        }
        inner.answered(outcome)
    }

    /// Give up a server cursor that still has rows to fetch, so it is closed
    /// with the next request (jnana patch). Call it once, when abandoning a
    /// result before `has_more_rows` turned false; exhausted results, DML and
    /// DDL are released by the driver itself. Does nothing when the statement
    /// cache is on (cached statements own their cursors) or the id is 0.
    pub async fn release_cursor(&self, cursor_id: u16) {
        self.inner.lock().await.queue_cursor_close(cursor_id);
    }

    /// Fetch rows from a REF CURSOR
    ///
    /// This method fetches rows from a REF CURSOR that was returned from a
    /// PL/SQL procedure or function. The cursor contains the column metadata
    /// and cursor ID needed to fetch the rows.
    ///
    /// # Arguments
    ///
    /// * `cursor` - The REF CURSOR returned from PL/SQL
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use oracle_rs::{Connection, BindParam, Value};
    ///
    /// // Call a procedure that returns a REF CURSOR
    /// let result = conn.execute_plsql(
    ///     "BEGIN OPEN :1 FOR SELECT id, name FROM employees; END;",
    ///     &[BindParam::output_cursor()]
    /// ).await?;
    ///
    /// // Get the cursor and fetch rows
    /// if let Value::Cursor(cursor) = &result.out_values[0] {
    ///     let rows = conn.fetch_cursor(cursor).await?;
    ///     println!("Fetched {} rows", rows.row_count());
    ///     for row in &rows.rows {
    ///         println!("{:?}", row);
    ///     }
    /// }
    /// ```
    pub async fn fetch_cursor(&self, cursor: &crate::types::RefCursor) -> Result<QueryResult> {
        self.fetch_cursor_with_size(cursor, 100).await
    }

    /// Fetch rows from a REF CURSOR with a specified fetch size
    ///
    /// This is the same as `fetch_cursor` but allows specifying how many
    /// rows to fetch at once.
    ///
    /// REF CURSORs use an ExecuteMessage with only the FETCH option because
    /// the cursor is already open from the PL/SQL execution. The cursor_id
    /// and column metadata were obtained when the REF CURSOR was returned.
    ///
    /// # Arguments
    ///
    /// * `cursor` - The REF CURSOR returned from PL/SQL
    /// * `fetch_size` - Number of rows to fetch (default is 100)
    pub async fn fetch_cursor_with_size(
        &self,
        cursor: &crate::types::RefCursor,
        fetch_size: u32,
    ) -> Result<QueryResult> {
        use crate::messages::ExecuteMessage;

        if cursor.cursor_id() == 0 {
            return Err(Error::InvalidCursor("Cursor ID is 0 (not initialized)".to_string()));
        }

        self.ensure_ready().await?;

        // REF CURSOR uses ExecuteMessage with FETCH only (no SQL, no EXECUTE)
        // Create a statement with the cursor's metadata
        let mut stmt = Statement::new(""); // No SQL for REF CURSOR
        stmt.set_cursor_id(cursor.cursor_id());
        stmt.set_columns(cursor.columns().to_vec());
        stmt.set_executed(true); // Already executed by Oracle
        stmt.set_statement_type(crate::statement::StatementType::Query); // This is a query cursor

        // Build execute message with only FETCH option
        let options = crate::messages::ExecuteOptions::for_ref_cursor(fetch_size);
        let mut execute_msg = ExecuteMessage::new(&stmt, options);

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let seq_num = inner.next_sequence_number();
        execute_msg.set_sequence_number(seq_num);

        let request = execute_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty cursor response".to_string()));
        }

        // Check for MARKER packet (indicates error)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            inner.queue_cursor_close(cursor.cursor_id());
            let parsed = self.parse_error_response(&error_response[PACKET_HEADER_SIZE..]);
            return inner.answered(parsed);
        }

        // Parse query response - use cursor's columns since they're already defined
        let caps = inner.capabilities.clone();
        // jnana patch: a batch can span several packets, and its last row
        // seeds the duplicate columns of the next fetch (patch 16). This is
        // called again for each further batch of a returned cursor (patch 40).
        let mut response = response.to_vec();
        let previous_row = inner.last_rows.get(&cursor.cursor_id()).cloned();
        let parsed = loop {
            match self.parse_fetch_response(&response[PACKET_HEADER_SIZE..], cursor.columns(), &caps, previous_row.clone()) {
                Err(Error::BufferUnderflow { .. }) => {
                    if let Some(marker) = inner.append_next_packet_or_marker(&mut response).await? {
                        let error_response = inner.handle_marker_reset(&marker).await?;
                        inner.queue_cursor_close(cursor.cursor_id());
                        let parsed = self.parse_error_response(&error_response[PACKET_HEADER_SIZE..]);
                        return inner.answered(parsed);
                    }
                }
                other => break other,
            }
        };
        // jnana patch 40: as after `fetch_more`, a finished or failed cursor
        // is closed with the next request.
        match &parsed {
            Ok(result) if !result.has_more_rows => inner.queue_cursor_close(cursor.cursor_id()),
            Ok(result) => {
                if let Some(last) = result.rows.last() {
                    inner.last_rows.insert(cursor.cursor_id(), last.values().to_vec());
                }
            }
            Err(Error::OracleError { .. }) => inner.queue_cursor_close(cursor.cursor_id()),
            _ => {}
        }
        inner.answered(parsed)
    }

    /// Fetch rows from an implicit result set
    ///
    /// Implicit results are returned via `DBMS_SQL.RETURN_RESULT` from PL/SQL.
    /// They contain cursor metadata but no rows until fetched.
    ///
    /// # Arguments
    ///
    /// * `result` - The implicit result from PL/SQL execution
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let plsql_result = conn.execute_plsql(r#"
    ///     declare
    ///         c sys_refcursor;
    ///     begin
    ///         open c for select * from employees;
    ///         dbms_sql.return_result(c);
    ///     end;
    /// "#, &[]).await?;
    ///
    /// for implicit in plsql_result.implicit_results.iter() {
    ///     let rows = conn.fetch_implicit_result(implicit).await?;
    ///     println!("Fetched {} rows", rows.row_count());
    /// }
    /// ```
    pub async fn fetch_implicit_result(&self, result: &ImplicitResult) -> Result<QueryResult> {
        self.fetch_implicit_result_with_size(result, 100).await
    }

    /// Fetch rows from an implicit result set with a specified fetch size
    pub async fn fetch_implicit_result_with_size(
        &self,
        result: &ImplicitResult,
        fetch_size: u32,
    ) -> Result<QueryResult> {
        // Convert implicit result to RefCursor and use fetch_cursor mechanism
        let cursor = crate::types::RefCursor::new(result.cursor_id, result.columns.clone());
        self.fetch_cursor_with_size(&cursor, fetch_size).await
    }

    /// Parse fetch response to extract additional rows
    ///
    /// REF CURSOR fetch responses contain a series of messages:
    /// - RowHeader (6): Contains metadata about the following row data
    /// - RowData (7): Contains the actual row values
    /// - Error (4): Contains error info with cursor_id and row counts
    /// `previous_row` is the last row the cursor returned before this fetch
    /// (jnana patch): the server marks a column of the batch's first row as
    /// "same as the previous row" across the batch boundary too.
    fn parse_fetch_response(
        &self,
        payload: &[u8],
        columns: &[ColumnInfo],
        caps: &Capabilities,
        previous_row: Option<Vec<Value>>,
    ) -> Result<QueryResult> {
        if payload.len() < 3 {
            return Err(Error::Protocol("Fetch response too short".to_string()));
        }

        let mut buf = ReadBuffer::from_slice(payload);
        let mut rows = Vec::new();
        let mut has_more_rows = false;
        let mut complete = false;

        // Bit vector for duplicate column optimization
        let mut bit_vector: Option<Vec<u8>> = None;
        let mut previous_row_values: Option<Vec<Value>> = previous_row;

        // Skip data flags
        buf.skip(2)?;

        // Process multiple messages in the response
        while buf.remaining() >= 1 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                x if x == MessageType::RowHeader as u8 => {
                    // Skip row header metadata (per Python's _process_row_header)
                    buf.skip(1)?; // flags
                    buf.skip_ub2()?; // num requests
                    buf.skip_ub4()?; // iteration number
                    buf.skip_ub4()?; // num iters
                    buf.skip_ub2()?; // buffer length
                    let num_bytes = buf.read_ub4()?;
                    if num_bytes > 0 {
                        buf.skip(1)?; // skip repeated length
                        // This bit vector in row header is for the following row data
                        let bv = buf.read_bytes_vec(num_bytes as usize)?;
                        bit_vector = Some(bv);
                    }
                    let rxhrid_bytes = buf.read_ub4()?;
                    if rxhrid_bytes > 0 {
                        buf.skip_raw_bytes_chunked()?;
                    }
                }
                x if x == MessageType::RowData as u8 => {
                    // Parse actual row data with bit vector support
                    let row = self.parse_row_data_with_bitvector(
                        &mut buf,
                        columns,
                        caps,
                        bit_vector.as_deref(),
                        previous_row_values.as_ref(),
                    )?;
                    previous_row_values = Some(row.values().to_vec());
                    bit_vector = None;
                    rows.push(row);
                }
                x if x == MessageType::BitVector as u8 => {
                    // BitVector indicates which columns have actual data vs duplicates
                    let _num_columns_sent = buf.read_ub2()?;
                    let num_bytes = (columns.len() + 7) / 8; // Round up
                    if num_bytes > 0 {
                        let bv = buf.read_bytes_vec(num_bytes)?;
                        bit_vector = Some(bv);
                    }
                    // Continue processing - RowData follows
                }
                x if x == MessageType::Error as u8 => {
                    // Error message contains row count and cursor info
                    // jnana patch: parse_error_message_info misread the rowid and
                    // the 20c fields, and derived "more rows" from the cumulative
                    // row count (always > 0). Like python-oracledb: more rows unless
                    // ORA-01403 (no data found).
                    let (error_code, error_msg, _cid, _rc) = self.parse_error_info_with_rowcount(&mut buf)?;
                    has_more_rows = error_code == 0;
                    if error_code != 0 && error_code != 1403 { // 1403 = no data found
                        return Err(Error::OracleError {
                            code: error_code,
                            message: error_msg.unwrap_or_default(),
                        });
                    }
                    complete = true;
                    break; // Error message marks end of response
                }
                // jnana patch 40: a fetch sent as an execute (a returned
                // cursor's) answers with return parameters before the status.
                // Stopping there read as "no more rows".
                x if x == MessageType::Parameter as u8 => {
                    self.parse_return_parameters(&mut buf)?;
                }
                x if x == MessageType::DescribeInfo as u8 => {
                    buf.skip_raw_bytes_chunked()?;
                    self.parse_describe_info(&mut buf, caps.ttc_field_version)?;
                }
                other => match read_aside(other, &mut buf)? {
                    // A status usually marks the end.
                    Aside::CallStatus if buf.remaining() == 0 => {
                        complete = true;
                        break;
                    }
                    Aside::End => {
                        complete = true;
                        break;
                    }
                    _ => {}
                },
            }
        }
        if !complete {
            // Ran out of data at a message boundary: more packets follow (jnana patch).
            return Err(Error::BufferUnderflow { needed: 1, available: 0 });
        }

        Ok(QueryResult {
            columns: columns.to_vec(),
            rows,
            rows_affected: 0,
            has_more_rows,
            cursor_id: 0,
        })
    }

    /// Parse error message info including cursor_id and row counts
    #[allow(dead_code)] // jnana patch: superseded by parse_error_info_with_rowcount
    fn parse_error_message_info(&self, buf: &mut ReadBuffer) -> Result<(u32, String, bool)> {
        let _call_status = buf.read_ub4()?; // end of call status
        buf.skip_ub2()?; // end to end seq#
        buf.skip_ub4()?; // current row number
        buf.skip_ub2()?; // error number
        buf.skip_ub2()?; // array elem error
        buf.skip_ub2()?; // array elem error
        let _cursor_id = buf.read_ub2()?; // cursor id
        let _error_pos = buf.read_sb2()?; // error position
        buf.skip(1)?; // sql type
        buf.skip(1)?; // fatal?
        buf.skip(1)?; // flags
        buf.skip(1)?; // user cursor options
        buf.skip(1)?; // UPI parameter
        let flags = buf.read_u8()?; // flags
        // Skip rowid - fixed 10 bytes in Oracle format
        buf.skip(10)?; // rowid is 10 bytes
        buf.skip_ub4()?; // OS error
        buf.skip(1)?; // statement number
        buf.skip(1)?; // call number
        buf.skip_ub2()?; // padding
        buf.skip_ub4()?; // success iters
        let num_bytes = buf.read_ub4()?; // oerrdd
        if num_bytes > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // Skip batch error codes
        let num_errors = buf.read_ub2()?;
        if num_errors > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // Skip batch error offsets
        let num_offsets = buf.read_ub4()?;
        if num_offsets > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // Skip batch error messages
        let temp16 = buf.read_ub2()?;
        if temp16 > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // Read extended error info
        let error_num = buf.read_ub4()?;
        let row_count = buf.read_ub8()?;
        let more_rows = row_count > 0 || (flags & 0x20) != 0;

        // Read error message if present
        let error_msg = if error_num != 0 {
            buf.read_string_with_length()?.unwrap_or_default()
        } else {
            String::new()
        };

        Ok((error_num, error_msg, more_rows))
    }

    /// Open a scrollable cursor for bidirectional navigation
    ///
    /// Scrollable cursors allow moving forward and backward through result sets,
    /// jumping to specific positions, and fetching from various locations.
    ///
    /// # Arguments
    ///
    /// * `sql` - SQL query to execute
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let mut cursor = conn.open_scrollable_cursor("SELECT * FROM employees").await?;
    ///
    /// // Move to different positions
    /// let first = conn.scroll(&mut cursor, FetchOrientation::First, 0).await?;
    /// let last = conn.scroll(&mut cursor, FetchOrientation::Last, 0).await?;
    /// let row5 = conn.scroll(&mut cursor, FetchOrientation::Absolute, 5).await?;
    ///
    /// conn.close_cursor(&mut cursor).await?;
    /// ```
    pub async fn open_scrollable_cursor(&self, sql: &str) -> Result<ScrollableCursor> {
        self.ensure_ready().await?;

        let statement = Statement::new(sql);

        // For scrollable cursors, execute with scrollable flag and prefetch 1 row
        // to get column metadata. The scroll() method will fetch actual rows at
        // specific positions.
        let mut options = ExecuteOptions::for_query(1); // prefetch 1 row for column info

        options.scrollable = true;

        let mut execute_msg = ExecuteMessage::new(&statement, options);

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let seq_num = inner.next_sequence_number();
        execute_msg.set_sequence_number(seq_num);
        let request = execute_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;

        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty scrollable cursor response".to_string()));
        }

        // Check for MARKER packet (indicates error - requires reset protocol)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            // Handle marker reset protocol and get the error packet
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            // Parse error response to extract the actual Oracle error
            let parsed = self.parse_error_response(payload);
            let _: QueryResult = inner.answered(parsed)?;
            // If we get here without error, something unexpected happened
            return Err(Error::Protocol("Unexpected successful response after MARKER".to_string()));
        }

        // Parse describe info to get columns
        let payload = &response[PACKET_HEADER_SIZE..];
        let parsed = self.parse_query_response(payload, &inner.capabilities);
        let result = inner.answered(parsed)?;

        Ok(ScrollableCursor::new(result.cursor_id, result.columns))
    }

    /// Scroll to a position in a scrollable cursor and fetch rows
    ///
    /// # Arguments
    ///
    /// * `cursor` - The scrollable cursor to scroll
    /// * `orientation` - The direction/mode of scrolling
    /// * `offset` - Position offset (used for Absolute and Relative modes)
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// // Go to first row
    /// let first = conn.scroll(&mut cursor, FetchOrientation::First, 0).await?;
    ///
    /// // Go to absolute position 10
    /// let row10 = conn.scroll(&mut cursor, FetchOrientation::Absolute, 10).await?;
    ///
    /// // Move 5 rows forward from current position
    /// let plus5 = conn.scroll(&mut cursor, FetchOrientation::Relative, 5).await?;
    ///
    /// // Move 3 rows backward
    /// let minus3 = conn.scroll(&mut cursor, FetchOrientation::Relative, -3).await?;
    /// ```
    pub async fn scroll(
        &self,
        cursor: &mut ScrollableCursor,
        orientation: FetchOrientation,
        offset: i64,
    ) -> Result<ScrollResult> {
        self.ensure_ready().await?;

        if !cursor.is_open() {
            return Err(Error::CursorClosed);
        }

        // Create a statement for the scroll operation (uses the existing cursor)
        let mut stmt = Statement::new("");
        stmt.set_cursor_id(cursor.cursor_id);
        stmt.set_columns(cursor.columns.clone());
        stmt.set_executed(true);
        stmt.set_statement_type(crate::statement::StatementType::Query);

        // Build execute message with scroll_operation=true
        let mut options = ExecuteOptions::for_query(1);
        options.scrollable = true;
        options.scroll_operation = true;
        options.fetch_orientation = orientation as u32;
        // Calculate fetch_pos based on orientation
        options.fetch_pos = match orientation {
            FetchOrientation::First => 1,
            FetchOrientation::Last => 0, // Server calculates
            FetchOrientation::Absolute => offset.max(0) as u32,
            FetchOrientation::Relative => (cursor.position + offset).max(0) as u32,
            FetchOrientation::Next => (cursor.position + 1).max(0) as u32,
            FetchOrientation::Prior => (cursor.position - 1).max(0) as u32,
            FetchOrientation::Current => cursor.position.max(0) as u32,
        };

        let mut execute_msg = ExecuteMessage::new(&stmt, options);

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let seq_num = inner.next_sequence_number();
        execute_msg.set_sequence_number(seq_num);
        let request = execute_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty scroll response".to_string()));
        }

        // Check for MARKER packet
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let parsed = self.parse_error_response(payload);
            let _: QueryResult = inner.answered(parsed)?;
            return Err(Error::Protocol("Scroll operation failed".to_string()));
        }

        let payload = &response[PACKET_HEADER_SIZE..];
        // Use cursor's columns since Oracle doesn't re-send column metadata for scroll operations
        let parsed = self.parse_query_response_with_columns(payload, &inner.capabilities, &cursor.columns);
        let query_result = inner.answered(parsed)?;

        // Use position from Oracle's response (rows_affected contains the row position)
        // For scrollable cursors, Oracle returns the row number in error_info.rowcount
        let new_position = if !query_result.rows.is_empty() {
            // Position is the actual row number from Oracle
            query_result.rows_affected as i64
        } else {
            // No rows returned - calculate position based on orientation
            match orientation {
                FetchOrientation::First => 0, // Before first
                FetchOrientation::Last => cursor.row_count.unwrap_or(0) as i64 + 1, // After last
                FetchOrientation::Next => cursor.position + 1,
                FetchOrientation::Prior => cursor.position - 1,
                FetchOrientation::Absolute => offset,
                FetchOrientation::Relative => cursor.position + offset,
                FetchOrientation::Current => cursor.position,
            }
        };

        cursor.update_position(new_position);

        let mut result = ScrollResult::new(query_result.rows, new_position);
        result.at_end = !query_result.has_more_rows;
        result.at_beginning = new_position <= 1;

        Ok(result)
    }

    /// Close a scrollable cursor
    ///
    /// # Arguments
    ///
    /// * `cursor` - The scrollable cursor to close
    pub async fn close_cursor(&self, cursor: &mut ScrollableCursor) -> Result<()> {
        if !cursor.is_open() {
            return Ok(());
        }

        // Send close cursor message
        // For now, just mark it as closed - the cursor will be cleaned up
        // when the connection is closed or reused
        cursor.mark_closed();
        Ok(())
    }

    /// Get type information for a database object or collection type
    ///
    /// This method queries Oracle's data dictionary to retrieve type metadata
    /// for collections (VARRAY, Nested Table) and user-defined object types.
    ///
    /// # Arguments
    ///
    /// * `type_name` - Fully qualified type name (e.g., "SCHEMA.TYPE_NAME" or just "TYPE_NAME")
    ///
    /// # Returns
    ///
    /// A `DbObjectType` containing the type metadata, including:
    /// - Schema and type name
    /// - Whether it's a collection
    /// - Collection type (VARRAY, Nested Table, etc.)
    /// - Element type for collections
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let number_array = conn.get_type("MY_NUMBER_ARRAY").await?;
    /// assert!(number_array.is_collection);
    /// ```
    pub async fn get_type(&self, type_name: &str) -> Result<crate::dbobject::DbObjectType> {
        use crate::dbobject::{CollectionType, DbObjectType};

        self.ensure_ready().await?;

        // Parse type name into schema and name
        let (schema, name) = parse_type_name(type_name, &self.config.username);

        // First, query ALL_TYPES to get basic type info
        let type_info = self
            .query(
                "SELECT typecode, type_oid FROM all_types WHERE owner = :1 AND type_name = :2",
                &[Value::String(schema.clone()), Value::String(name.clone())],
            )
            .await?;

        if type_info.rows.is_empty() {
            return Err(Error::OracleError {
                code: 4043, // ORA-04043: object does not exist
                message: format!("Type {}.{} not found", schema, name),
            });
        }

        let row = &type_info.rows[0];
        let typecode = row.get(0).and_then(|v| v.as_str()).unwrap_or("");
        let type_oid = row.get(1).and_then(|v| v.as_bytes()).map(|b| b.to_vec());

        // Check if it's a collection
        if typecode == "COLLECTION" {
            // Query ALL_COLL_TYPES for collection details
            let coll_info = self.query(
                "SELECT coll_type, elem_type_name, elem_type_owner, upper_bound FROM all_coll_types WHERE owner = :1 AND type_name = :2",
                &[Value::String(schema.clone()), Value::String(name.clone())],
            ).await?;

            if coll_info.rows.is_empty() {
                return Err(Error::OracleError {
                    code: 4043,
                    message: format!("Collection type {}.{} metadata not found", schema, name),
                });
            }

            let coll_row = &coll_info.rows[0];
            let coll_type_str = coll_row.get(0).and_then(|v| v.as_str()).unwrap_or("");
            let elem_type_name = coll_row.get(1).and_then(|v| v.as_str()).unwrap_or("VARCHAR2");
            let _elem_type_owner = coll_row.get(2).and_then(|v| v.as_str());

            let collection_type = match coll_type_str {
                "VARYING ARRAY" => CollectionType::Varray,
                "TABLE" => CollectionType::NestedTable,
                _ => CollectionType::Varray, // Default
            };

            let element_type = oracle_type_from_name(elem_type_name);

            let mut obj_type = DbObjectType::collection(schema, name, collection_type, element_type);
            obj_type.oid = type_oid;
            Ok(obj_type)
        } else {
            // Regular object type (not yet fully implemented)
            let mut obj_type = DbObjectType::new(schema, name);
            obj_type.oid = type_oid;
            Ok(obj_type)
        }
    }

    /// Internal: Execute a query statement with optional bind parameters
    async fn execute_query_with_params(&self, statement: &Statement, params: &[Value]) -> Result<QueryResult> {
        unbound_check(statement, params)?;
        let prefetch_rows = 100; // Default prefetch

        // For first execution, check if we might have LOBs (no prefetch for safety)
        // This can be optimized later with describe-only first
        let options = ExecuteOptions::for_query(prefetch_rows);
        let mut execute_msg = ExecuteMessage::new(statement, options);

        // Set bind values if provided
        if !params.is_empty() {
            execute_msg.set_bind_values(params.to_vec());
        }

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let seq_num = inner.next_sequence_number();
        execute_msg.set_sequence_number(seq_num);
        let request = execute_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty query response".to_string()));
        }

        // Check for MARKER packet (indicates error - requires reset protocol)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            // Handle marker reset protocol and get the error packet
            let error_response = inner.handle_marker_reset(&response).await?;
            let parsed = self.parse_error_response(&error_response[PACKET_HEADER_SIZE..]);
            return inner.answered(parsed);
        }

        // Parse the response to extract columns and rows. jnana patch: the
        // prefetch can span several packets; read more until it parses.
        let mut response = response.to_vec();
        let parsed = loop {
            match self.parse_query_response(&response[PACKET_HEADER_SIZE..], &inner.capabilities) {
                Err(Error::BufferUnderflow { .. }) => inner.append_next_packet(&mut response).await?,
                other => break other,
            }
        };
        let mut result = inner.answered(parsed)?;

        // Check if any columns are LOB types that require defines
        let has_lob_columns = result.columns.iter().any(|col| col.is_lob());

        if has_lob_columns && !statement.requires_define() {
            // We need to re-execute with column defines
            // Create a modified statement with the define flag set
            let mut stmt_with_define = statement.clone();
            // jnana patch: with clobs_as_long, CLOB columns are defined as
            // LONG so their text comes with the rows; read as locators, each
            // value cost its own round trip (six CLOBs x 100 rows took 20 s
            // on a remote server). NCLOB (csfrm 2) stays a locator.
            let mut define_cols = result.columns.clone();
            if self.config.clobs_as_long {
                for col in &mut define_cols {
                    if col.oracle_type == OracleType::Clob && col.csfrm == 1 {
                        col.fetch_as_long = true;
                    }
                }
            }
            stmt_with_define.set_columns(define_cols);
            stmt_with_define.set_cursor_id(result.cursor_id);
            stmt_with_define.set_requires_define(true);
            stmt_with_define.set_no_prefetch(true);
            stmt_with_define.set_executed(true);

            // Re-execute with defines
            let define_options = ExecuteOptions::for_query(prefetch_rows);
            let mut define_msg = ExecuteMessage::new(&stmt_with_define, define_options);
            let seq_num = inner.next_sequence_number();
            define_msg.set_sequence_number(seq_num);

            let define_request = define_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;
            inner.send(&define_request).await?;

            // Receive the re-execute response
            let define_response = inner.receive().await?;
            if define_response.len() <= PACKET_HEADER_SIZE {
                return Err(Error::Protocol("Empty define response".to_string()));
            }

            // Check for MARKER packet
            let packet_type = define_response[4];
            if packet_type == PacketType::Marker as u8 {
                let error_response = inner.handle_marker_reset(&define_response).await?;
                let parsed = self.parse_error_response(&error_response[PACKET_HEADER_SIZE..]);
                return inner.answered(parsed);
            }

            // Parse the response with LOB data, using the columns we already know
            // jnana patch: read more packets until the response parses.
            let mut define_response = define_response.to_vec();
            let define_columns = stmt_with_define.columns().to_vec();
            let parsed = loop {
                match self.parse_query_response_with_columns(
                    &define_response[PACKET_HEADER_SIZE..],
                    &inner.capabilities,
                    &define_columns,
                ) {
                    Err(Error::BufferUnderflow { .. }) => inner.append_next_packet(&mut define_response).await?,
                    other => break other,
                }
            };
            result = inner.answered(parsed)?;
        }

        // jnana patch: the first fetch may mark columns of its first row as
        // repeating the last prefetched row; keep that row for it.
        if result.has_more_rows && result.cursor_id != 0 {
            match result.rows.last() {
                Some(last) => {
                    inner.last_rows.insert(result.cursor_id, last.values().to_vec());
                }
                None => {
                    inner.last_rows.remove(&result.cursor_id);
                }
            }
        }

        Ok(result)
    }

    /// Internal: Execute a DML statement with optional bind parameters
    async fn execute_dml_with_params(&self, statement: &Statement, params: &[Value]) -> Result<QueryResult> {
        unbound_check(statement, params)?;
        let options = ExecuteOptions::for_dml(false); // Don't auto-commit
        let mut execute_msg = ExecuteMessage::new(statement, options);

        // Set bind values if provided
        if !params.is_empty() {
            execute_msg.set_bind_values(params.to_vec());
        }

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let seq_num = inner.next_sequence_number();
        execute_msg.set_sequence_number(seq_num);
        let request = execute_msg.build_request_with_sdu(&inner.capabilities, large_sdu)?;

        inner.send(&request).await?;

        // Receive response
        let mut response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty DML response".to_string()));
        }

        // Check packet type - handle MARKER packets
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            // Need to do reset protocol and then get the actual response
            // Extract marker type from packet: after header (8 bytes) + data flags (2 bytes) + marker type (1 byte)
            let marker_type = if response.len() >= PACKET_HEADER_SIZE + 3 {
                response[PACKET_HEADER_SIZE + 2]
            } else {
                1 // Assume BREAK
            };

            // jnana patch: every marker during a call is the server breaking
            // it (a cancelled call: ALTER SYSTEM CANCEL SQL). Only a BREAK
            // used to be handled; any other marker fell through and was
            // parsed as an empty DML response, so the cancelled call reported
            // success (0 rows affected) instead of ORA-01013. jnana patch 26:
            // the RESET is always sent (python-oracledb `_reset`); patch 24
            // skipped it when the server's marker was already a RESET, and
            // the server then waited for it forever (a cancel hung the run).
            // A RESET already received skips waiting for the server's.
            self.send_marker(&mut inner, 2).await?;
            let mut got_reset = marker_type == 2;
            if !got_reset {
                // Wait for RESET marker back or DATA packet with error
                // The server may send: RESET marker, or BREAK marker followed by DATA, or just close
                let mut max_attempts = 5;
                loop {
                    match inner.receive().await {
                        Ok(pkt) => {
                            if pkt.len() < PACKET_HEADER_SIZE + 1 {
                                break;
                            }
                            let pkt_type = pkt[4];
                            if pkt_type == PacketType::Marker as u8 {
                                if pkt.len() >= PACKET_HEADER_SIZE + 3 {
                                    let mk_type = pkt[PACKET_HEADER_SIZE + 2];
                                    if mk_type == 2 {
                                        // Got RESET marker, break out
                                        got_reset = true;
                                        break;
                                    }
                                    // Got another BREAK marker - server may be acknowledging
                                    // Keep trying a few times
                                    max_attempts -= 1;
                                    if max_attempts == 0 {
                                        // Give up and return a generic error
                                        return Err(Error::Protocol(
                                            "Server rejected operation (multiple BREAK markers)".to_string()
                                        ));
                                    }
                                    continue;
                                }
                            } else if pkt_type == PacketType::Data as u8 {
                                // Got DATA packet - use this as the response (may contain error)
                                let parsed = self.parse_dml_response(&pkt[PACKET_HEADER_SIZE..], &inner.capabilities);
                                return inner.answered(parsed);
                            } else {
                                break;
                            }
                        }
                        Err(e) => {
                            // If we get EOF, the server may have closed the connection
                            // This can happen with temp LOB binding issues
                            inner.state = ConnectionState::Closed;
                            return Err(Error::Protocol(format!(
                                "Server closed connection during error handling: {}",
                                e
                            )));
                        }
                    }
                }
            }

            // After RESET, try to receive DATA packet with error response
            // Note: Some Oracle servers "quit immediately" after reset without sending
            // an error packet. In that case, we'll get EOF which is handled below.
            if got_reset {
                loop {
                    match inner.receive().await {
                        Ok(pkt) => {
                            if pkt.len() < PACKET_HEADER_SIZE + 1 {
                                // Too short, connection may be closing
                                break;
                            }
                            let pkt_type = pkt[4];
                            if pkt_type == PacketType::Marker as u8 {
                                // More markers, keep reading
                                continue;
                            } else if pkt_type == PacketType::Data as u8 {
                                // Got DATA packet, use this as the response
                                response = pkt;
                                break;
                            } else {
                                // Unknown packet type, return error
                                return Err(Error::Protocol(format!(
                                    "Unexpected packet type {} after reset",
                                    pkt_type
                                )));
                            }
                        }
                        Err(_e) => {
                            // EOF after reset is normal - server may close connection
                            // without sending error details. Return a descriptive error.
                            inner.state = ConnectionState::Closed;
                            return Err(Error::OracleError {
                                code: 0,
                                message: "Server rejected the operation and closed the connection. \
                                          This may happen when binding a temporary LOB to an INSERT statement. \
                                          Try using a different approach (e.g., DBMS_LOB procedures).".to_string(),
                            });
                        }
                    }
                }
            }
        }

        // jnana patch: a call the server broke never succeeds. If no DATA
        // packet followed the break, say so instead of parsing the marker
        // as an empty (successful) response.
        if response.len() > 4 && response[4] == PacketType::Marker as u8 {
            return Err(Error::Protocol(
                "Oracle broke off the call without an error message (it was cancelled or failed)".to_string(),
            ));
        }

        // Parse the response to extract rows affected (or error)
        let payload = &response[PACKET_HEADER_SIZE..];
        let parsed = self.parse_dml_response(payload, &inner.capabilities);
        inner.answered(parsed)
    }

    /// Parse query response to extract columns and rows
    ///
    /// Oracle sends multiple messages in a single response:
    /// - DescribeInfo (16): column metadata
    /// - RowHeader (6): row header info
    /// - RowData (7): actual column values
    /// - Error (4): completion status (may contain error or success)
    fn parse_query_response(&self, payload: &[u8], caps: &Capabilities) -> Result<QueryResult> {
        self.parse_query_response_with_columns(payload, caps, &[])
    }

    /// Parse query response with pre-known columns (for re-execute after define)
    fn parse_query_response_with_columns(
        &self,
        payload: &[u8],
        caps: &Capabilities,
        known_columns: &[ColumnInfo],
    ) -> Result<QueryResult> {
        if payload.len() < 3 {
            return Err(Error::Protocol("Query response too short".to_string()));
        }

        let mut buf = ReadBuffer::from_slice(payload);

        // Skip data flags
        buf.skip(2)?;

        // Use known columns if provided, otherwise parse from describe info
        let mut columns: Vec<ColumnInfo> = known_columns.to_vec();
        let mut rows: Vec<Row> = Vec::new();
        let mut cursor_id: u16 = 0;
        let mut row_count: u64 = 0;
        let mut end_of_response = false;
        let mut has_more_rows = false;

        // Bit vector for duplicate column optimization
        // When Some, indicates which columns have actual data (bit=1) vs duplicates (bit=0)
        let mut bit_vector: Option<Vec<u8>> = None;
        // Previous row values for copying duplicates
        let mut previous_row_values: Option<Vec<Value>> = None;

        // Process messages until we hit end of response or run out of data
        while !end_of_response && buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // DescribeInfo (16) - column metadata
                x if x == MessageType::DescribeInfo as u8 => {
                    // Skip chunked bytes first
                    buf.skip_raw_bytes_chunked()?;
                    let described = self.parse_describe_info(&mut buf, caps.ttc_field_version)?;
                    columns = redescribed(known_columns, described);
                }

                // RowHeader (6) - header info for rows
                x if x == MessageType::RowHeader as u8 => {
                    if let Some(bv) = self.parse_row_header(&mut buf)? {
                        bit_vector = Some(bv);
                    }
                }

                // RowData (7) - actual row values
                x if x == MessageType::RowData as u8 => {
                    let row = self.parse_row_data_with_bitvector(
                        &mut buf,
                        &columns,
                        caps,
                        bit_vector.as_deref(),
                        previous_row_values.as_ref(),
                    )?;
                    // Store this row's values for potential duplicate copying
                    previous_row_values = Some(row.values().to_vec());
                    // Clear bit vector after using it (it's per-row)
                    bit_vector = None;
                    rows.push(row);
                }

                // Error (4) - completion or error
                x if x == MessageType::Error as u8 => {
                    let (error_code, error_msg, cid, rc) = self.parse_error_info_with_rowcount(&mut buf)?;
                    cursor_id = cid;
                    row_count = rc;
                    // jnana patch: was always false; the server reports ORA-01403
                    // when the prefetch exhausted the cursor. No rows with error 0
                    // does not mean an empty result: the server sends no prefetch
                    // rows at all when a LONG / LONG RAW column is selected, and
                    // the rows only come with the first fetch. (An empty result
                    // is ORA-01403.)
                    has_more_rows = error_code == 0 && cid != 0;
                    if error_code != 0 && error_code != 1403 {
                        // 1403 is "no data found" which is not an error for queries
                        return Err(Error::OracleError {
                            code: error_code,
                            message: error_msg.unwrap_or_default(),
                        });
                    }
                    end_of_response = true;
                }

                // Parameter (8) - return parameters
                x if x == MessageType::Parameter as u8 => {
                    self.parse_return_parameters(&mut buf)?;
                }

                // BitVector (21) - column presence bitmap for sparse results
                // Bit=1 means actual data is sent, bit=0 means duplicate from previous row
                21 => {
                    // Read num columns sent
                    let _num_columns_sent = buf.read_ub2()?;
                    // Read bit vector (1 byte per 8 columns, rounded up)
                    let num_bytes = (columns.len() + 7) / 8;
                    if num_bytes > 0 {
                        let bv = buf.read_bytes_vec(num_bytes)?;
                        bit_vector = Some(bv);
                    }
                }

                // jnana patch 40: rows after an unknown message would be
                // lost without a word, so it is an error.
                other => {
                    if read_aside(other, &mut buf)? == Aside::End {
                        end_of_response = true;
                    }
                }
            }
        }
        if !end_of_response {
            // Ran out of data at a message boundary: more packets follow (jnana patch).
            return Err(Error::BufferUnderflow { needed: 1, available: 0 });
        }

        Ok(QueryResult {
            columns,
            rows,
            rows_affected: row_count,
            has_more_rows,
            cursor_id,
        })
    }

    /// Parse a PL/SQL response containing OUT parameter values
    ///
    /// PL/SQL responses may contain:
    /// - IoVector (11): bind directions for each parameter
    /// - RowData (7): OUT parameter values
    /// - FlushOutBinds (19): signals end of OUT bind data
    /// - Error (4): completion status
    fn parse_plsql_response(
        &self,
        payload: &[u8],
        caps: &Capabilities,
        params: &[BindParam],
    ) -> Result<PlsqlResult> {
        if payload.len() < 3 {
            return Err(Error::Protocol("PL/SQL response too short".to_string()));
        }

        let mut buf = ReadBuffer::from_slice(payload);

        // Skip data flags
        buf.skip(2)?;

        let mut out_values: Vec<Value> = Vec::new();
        let mut _out_indices: Vec<usize> = Vec::new();
        let mut row_count: u64 = 0;
        let mut cursor_id: Option<u16> = None;
        let mut end_of_response = false;
        // jnana patch: a Status message or End of response also ends the
        // response; without either the response continues in the next packet.
        let mut call_status = false;
        let mut implicit_results = ImplicitResults::new();

        // Create column infos for OUT params based on their oracle types
        let mut out_columns: Vec<ColumnInfo> = Vec::new();

        while !end_of_response && buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // IoVector (11) - bind directions from server
                x if x == MessageType::IoVector as u8 => {
                    let (indices, cols) = self.parse_io_vector(&mut buf, params)?;
                    _out_indices = indices;
                    out_columns = cols;
                }

                // RowHeader (6)
                x if x == MessageType::RowHeader as u8 => {
                    // PL/SQL OUT binds are a single row; no duplicates to resolve.
                    let _ = self.parse_row_header(&mut buf)?;
                }

                // RowData (7) - OUT parameter values
                x if x == MessageType::RowData as u8 => {
                    if !out_columns.is_empty() {
                        let row = self.parse_out_bind_row(&mut buf, &out_columns, caps)?;
                        // Extract values from the row into out_values
                        for (idx, value) in row.into_values().into_iter().enumerate() {
                            // Check if this is a cursor
                            if let Value::Cursor(cursor) = &value {
                                if cursor_id.is_none() && cursor.cursor_id() != 0 {
                                    cursor_id = Some(cursor.cursor_id());
                                }
                            }
                            // Map back to original param position if we have indices
                            if idx < out_values.len() {
                                out_values[idx] = value;
                            } else {
                                out_values.push(value);
                            }
                        }
                    } else {
                        // Skip the row data if we don't have column info
                        // This shouldn't normally happen
                        break;
                    }
                }

                // DescribeInfo (16) - for REF CURSOR describe
                x if x == MessageType::DescribeInfo as u8 => {
                    buf.skip_raw_bytes_chunked()?;
                    let cursor_columns = self.parse_describe_info(&mut buf, caps.ttc_field_version)?;
                    // Store cursor columns if needed
                    let _ = cursor_columns; // For now, just skip
                }

                // Error (4) - completion or error
                x if x == MessageType::Error as u8 => {
                    let (error_code, error_msg, _cid, rc) = self.parse_error_info_with_rowcount(&mut buf)?;
                    row_count = rc;
                    if error_code != 0 {
                        return Err(Error::OracleError {
                            code: error_code,
                            message: error_msg.unwrap_or_default(),
                        });
                    }
                    end_of_response = true;
                }

                // Parameter (8) - return parameters
                x if x == MessageType::Parameter as u8 => {
                    self.parse_return_parameters(&mut buf)?;
                }

                // ImplicitResultset (27) - result sets from DBMS_SQL.RETURN_RESULT
                x if x == MessageType::ImplicitResultset as u8 => {
                    let parsed_results = self.parse_implicit_results(&mut buf, caps)?;
                    implicit_results = parsed_results;
                }

                other => match read_aside(other, &mut buf)? {
                    // The call's status (jnana patch): the response counts
                    // as complete when the data ends here.
                    Aside::CallStatus => call_status = true,
                    Aside::End => end_of_response = true,
                    Aside::Read => {}
                },
            }
        }
        if !end_of_response && !call_status {
            // The data ended before the call's status: more packets follow
            // (execute_plsql reads the next one and parses again).
            return Err(Error::BufferUnderflow { needed: 1, available: 0 });
        }

        // If no IoVector was received, all params might be IN-only
        // In that case, out_values should be empty
        Ok(PlsqlResult {
            out_values,
            rows_affected: row_count,
            cursor_id,
            implicit_results,
        })
    }

    /// Parse implicit result sets from DBMS_SQL.RETURN_RESULT
    ///
    /// Format per Python base.pyx _process_implicit_result:
    /// - num_results: ub4 (number of implicit result sets)
    /// - For each result:
    ///   - num_bytes: ub1 + raw bytes (metadata to skip)
    ///   - describe_info: column metadata
    ///   - cursor_id: ub2
    fn parse_implicit_results(&self, buf: &mut ReadBuffer, caps: &Capabilities) -> Result<ImplicitResults> {
        let num_results = buf.read_ub4()?;
        let mut results = ImplicitResults::new();

        for _ in 0..num_results {
            // Skip metadata bytes
            let num_bytes = buf.read_u8()?;
            if num_bytes > 0 {
                buf.skip(num_bytes as usize)?;
            }

            // Parse column metadata for this result set
            let columns = self.parse_describe_info(buf, caps.ttc_field_version)?;

            // Read cursor ID
            let cursor_id = buf.read_ub2()?;

            // Create implicit result with metadata but no rows yet
            // Rows will be fetched separately using fetch_implicit_result
            let result = ImplicitResult::new(cursor_id, columns, Vec::new());
            results.add(result);
        }

        Ok(results)
    }

    /// Parse IO Vector message to get bind directions
    ///
    /// Returns a tuple of:
    /// - indices of OUT/INOUT parameters in the params list
    /// - column infos for parsing OUT values
    fn parse_io_vector(
        &self,
        buf: &mut ReadBuffer,
        params: &[BindParam],
    ) -> Result<(Vec<usize>, Vec<ColumnInfo>)> {
        // I/O vector format (from Python reference):
        // - skip 1 byte (flag)
        // - read ub2 (num requests)
        // - read ub4 (num iters)
        // - num_binds = num_iters * 256 + num_requests
        // - skip ub4 (num iters this time)
        // - skip ub2 (uac buffer length)
        // - read ub2 (num_bytes for bit vector), skip if > 0
        // - read ub2 (num_bytes for rowid), skip if > 0
        // - for each bind: read ub1 (bind_dir)

        buf.skip(1)?; // flag
        let num_requests = buf.read_ub2()? as u32;
        let num_iters = buf.read_ub4()?;
        let num_binds = num_iters * 256 + num_requests;
        let _ = buf.read_ub4()?; // num iters this time (discard)
        let _ = buf.read_ub2()?; // uac buffer length (discard)

        // Bit vector
        let num_bytes = buf.read_ub2()? as usize;
        if num_bytes > 0 {
            buf.skip(num_bytes)?;
        }

        // Rowid (raw bytes, not length-prefixed here)
        let num_bytes = buf.read_ub4()? as usize;
        if num_bytes > 0 {
            buf.skip_raw_bytes_chunked()?; // Skip rowid bytes using chunked read
        }

        // Read bind directions
        let mut out_indices = Vec::new();
        let mut out_columns = Vec::new();

        for i in 0..(num_binds as usize).min(params.len()) {
            let dir_byte = buf.read_u8()?;
            let dir = BindDirection::try_from(dir_byte).unwrap_or(BindDirection::Input);

            // If this is not an INPUT-only parameter, it has OUT data
            if dir != BindDirection::Input {
                out_indices.push(i);

                // Create a column info for parsing the OUT value
                let param = &params[i];
                let mut col = ColumnInfo::new(format!("OUT_{}", i), param.oracle_type);
                col.buffer_size = param.buffer_size;
                col.data_size = param.buffer_size;
                col.nullable = true;

                // For collection OUT params, extract element type from the placeholder
                if let Some(Value::Collection(ref placeholder)) = param.value {
                    if let Some(Value::Integer(elem_type_code)) = placeholder.get("_element_type") {
                        col.element_type = crate::constants::OracleType::try_from(*elem_type_code as u8).ok();
                    }
                }

                out_columns.push(col);
            }
        }

        Ok((out_indices, out_columns))
    }

    /// Parse row header (TNS_MSG_TYPE_ROW_HEADER = 6)
    /// Returns the row header's bit vector, which (like python-oracledb's
    /// `_process_row_header`) marks the following row's duplicate columns.
    /// jnana patch: it used to be skipped, so a row repeating a value of the
    /// previous row (e.g. the same OWNER) was misparsed and ended the result.
    fn parse_row_header(&self, buf: &mut ReadBuffer) -> Result<Option<Vec<u8>>> {
        buf.skip_ub1()?;  // flags
        buf.skip_ub2()?;  // num requests
        buf.skip_ub4()?;  // iteration number
        buf.skip_ub4()?;  // num iters
        buf.skip_ub2()?;  // buffer length
        let num_bytes = buf.read_ub4()? as usize;
        let mut bit_vector = None;
        if num_bytes > 0 {
            buf.skip_ub1()?;  // skip repeated length
            bit_vector = Some(buf.read_bytes_vec(num_bytes)?);
        }
        let num_bytes = buf.read_ub4()? as usize;
        if num_bytes > 0 {
            buf.skip_raw_bytes_chunked()?;  // rxhrid
        }
        Ok(bit_vector)
    }

    /// Parse return parameters (TNS_MSG_TYPE_PARAMETER = 8)
    fn parse_return_parameters(&self, buf: &mut ReadBuffer) -> Result<()> {
        self.parse_return_parameters_internal(buf, false).map(|_| ())
    }

    /// Parse return parameters with optional row counts extraction
    /// When `want_row_counts` is true, attempts to read arraydmlrowcounts from the response.
    fn parse_return_parameters_internal(
        &self,
        buf: &mut ReadBuffer,
        want_row_counts: bool,
    ) -> Result<Option<Vec<u64>>> {
        // Per Python's _process_return_parameters
        let num_params = buf.read_ub2()?;  // al8o4l (ignored)
        for _ in 0..num_params {
            buf.skip_ub4()?;
        }

        let al8txl = buf.read_ub2()?;  // al8txl (ignored)
        if al8txl > 0 {
            buf.skip(al8txl as usize)?;
        }

        // num key/value pairs - skip for now
        let num_pairs = buf.read_ub2()?;
        for _ in 0..num_pairs {
            // jnana patch 40: each value follows its length only when that
            // isn't 0 (python-oracledb's `_process_keyword_value_pairs`).
            if buf.read_ub2()? > 0 {
                buf.read_bytes_with_length()?; // text value
            }
            if buf.read_ub2()? > 0 {
                buf.read_bytes_with_length()?; // binary value
            }
            buf.skip_ub2()?; // keyword num
        }

        // registration
        let num_bytes = buf.read_ub2()?;
        if num_bytes > 0 {
            buf.skip(num_bytes as usize)?;
        }

        // If arraydmlrowcounts was requested, parse the row counts
        if want_row_counts && buf.remaining() >= 4 {
            let num_rows = buf.read_ub4()? as usize;
            let mut row_counts = Vec::with_capacity(num_rows);
            for _ in 0..num_rows {
                let count = buf.read_ub8()?;
                row_counts.push(count);
            }
            Ok(Some(row_counts))
        } else {
            Ok(None)
        }
    }

    /// Parse a single row of data
    #[allow(dead_code)] // jnana patch: PL/SQL OUT binds use parse_out_bind_row
    fn parse_row_data_single(
        &self,
        buf: &mut ReadBuffer,
        columns: &[ColumnInfo],
        caps: &Capabilities,
    ) -> Result<Row> {
        let mut values = Vec::with_capacity(columns.len());

        for col in columns {
            let value = self.parse_column_value(buf, col, caps)?;
            values.push(value);
        }

        Ok(Row::new(values))
    }

    /// The OUT bind values of a PL/SQL call (jnana patch). Unlike a fetched
    /// row, each value is followed by its actual length (sb4), as in
    /// python-oracledb's `_process_column_data` (`if not self.in_fetch`):
    /// negative on a BOOLEAN means NULL, any other non-zero length on a
    /// value means it was truncated. Read as a fetched row, the second
    /// value started at the first one's length byte, so every value after
    /// the first was wrong (DBMS_OUTPUT lines were lost).
    fn parse_out_bind_row(&self, buf: &mut ReadBuffer, columns: &[ColumnInfo], caps: &Capabilities) -> Result<Row> {
        let mut values = Vec::with_capacity(columns.len());
        for (i, col) in columns.iter().enumerate() {
            let mut value = self.parse_column_value(buf, col, caps)?;
            let header = buf.read_u8()?;
            let negative = header & 0x80 != 0;
            let len = (header & 0x7f) as usize;
            if len > 4 {
                return Err(Error::Protocol(format!("OUT bind {}: length field of {len} bytes", i + 1)));
            }
            let mut actual: u32 = 0;
            for _ in 0..len {
                actual = (actual << 8) | buf.read_u8()? as u32;
            }
            if negative && col.oracle_type == crate::constants::OracleType::Boolean {
                value = Value::Null;
            } else if actual != 0 && !matches!(value, Value::Null) {
                return Err(Error::Protocol(format!(
                    "OUT bind {} was truncated: the value has {actual} units, more than its buffer of {}",
                    i + 1,
                    col.buffer_size
                )));
            }
            values.push(value);
        }
        Ok(Row::new(values))
    }

    /// Parse a single row of data with bit vector support for duplicate column optimization
    ///
    /// Oracle sends a BitVector message before RowData when some columns have the same
    /// value as the previous row. Bits that are SET (1) indicate data is sent in the buffer;
    /// bits that are CLEAR (0) indicate the value should be copied from the previous row.
    fn parse_row_data_with_bitvector(
        &self,
        buf: &mut ReadBuffer,
        columns: &[ColumnInfo],
        caps: &Capabilities,
        bit_vector: Option<&[u8]>,
        previous_values: Option<&Vec<Value>>,
    ) -> Result<Row> {
        let mut values = Vec::with_capacity(columns.len());

        for (col_idx, col) in columns.iter().enumerate() {
            // Check if this column is a duplicate (bit=0 means duplicate)
            let is_duplicate = if let Some(bv) = bit_vector {
                let byte_num = col_idx / 8;
                let bit_num = col_idx % 8;
                if byte_num < bv.len() {
                    // If bit is 0, it's a duplicate
                    (bv[byte_num] & (1 << bit_num)) == 0
                } else {
                    false
                }
            } else {
                false
            };

            if is_duplicate {
                // Copy value from previous row
                if let Some(prev) = previous_values {
                    if col_idx < prev.len() {
                        values.push(prev[col_idx].clone());
                    } else {
                        // Shouldn't happen, but fallback to null
                        values.push(Value::Null);
                    }
                } else {
                    // No previous row (shouldn't happen for duplicate), fallback to null
                    values.push(Value::Null);
                }
            } else if col.data_size == 0
                && !col.is_lob()
                && col.oracle_type != OracleType::Urowid
                && !matches!(
                    col.fetch_type(),
                    OracleType::Long
                        | OracleType::LongRaw
                        | OracleType::Urowid
                        | OracleType::Cursor
                        | OracleType::Object
                        | OracleType::Json
                        | OracleType::Vector
                )
            {
                // jnana patch: a column with no buffer (e.g. a bare NULL literal)
                // sends no data; reading a value here consumed the next row's
                // bytes. Same rule as python-oracledb's _process_column_data.
                values.push(Value::Null);
            } else {
                // Read actual value from buffer
                let value = self.parse_column_value(buf, col, caps)?;
                // jnana patch: in fetched rows a LONG / LONG RAW value is
                // followed by a null indicator (SB4) and a return code (UB4),
                // as in python-oracledb's _process_column_data.
                if matches!(col.fetch_type(), OracleType::Long | OracleType::LongRaw) {
                    // SB4: a length byte whose top bit is the sign.
                    let length = buf.read_u8()? & 0x7f;
                    buf.skip(usize::from(length))?;
                    buf.skip_ub4()?;
                }
                values.push(value);
            }
        }

        Ok(Row::new(values))
    }

    /// Parse a single column value from the buffer
    fn parse_column_value(&self, buf: &mut ReadBuffer, col: &ColumnInfo, caps: &Capabilities) -> Result<Value> {
        use crate::constants::OracleType;

        // Handle LOB columns specially - they have a different format
        if col.is_lob() {
            return self.parse_lob_value(buf, col);
        }

        // Handle CURSOR type - REF CURSOR from PL/SQL
        if col.oracle_type == OracleType::Cursor {
            return self.parse_cursor_value(buf, caps);
        }

        // Handle Object type - collections (VARRAY, Nested Table) and UDTs
        if col.oracle_type == OracleType::Object {
            return self.parse_object_value(buf, col);
        }

        // jnana patch: ROWID and UROWID have forms of their own (they were
        // read as text bytes).
        match col.fetch_type() {
            OracleType::Rowid => return parse_rowid_value(buf),
            OracleType::Urowid => return parse_urowid_value(buf),
            _ => {}
        }

        // Read the value based on the column type
        // First, check if it's NULL
        let data = buf.read_bytes_with_length()?;

        match data {
            None => Ok(Value::Null),
            Some(bytes) if bytes.is_empty() => Ok(Value::Null),
            Some(bytes) => {
                // Decode based on oracle type (jnana patch: as fetched, so a
                // CLOB defined as LONG decodes as text)
                match col.fetch_type() {
                    OracleType::Number | OracleType::BinaryInteger => {
                        // Oracle NUMBER format - decode to string
                        let num = crate::types::decode_oracle_number(&bytes)?;
                        Ok(Value::String(num.value))
                    }
                    // jnana patch: NCHAR / NVARCHAR2 (charset form 2) travel in
                    // the national character set, as python-oracledb reads them.
                    OracleType::Varchar | OracleType::Char
                        if col.csfrm == 2 && caps.ncharset_id == crate::constants::charset::UTF16 =>
                    {
                        let units: Vec<u16> = bytes.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]])).collect();
                        Ok(Value::String(String::from_utf16_lossy(&units)))
                    }
                    OracleType::Varchar | OracleType::Char | OracleType::Long => {
                        let s = String::from_utf8_lossy(&bytes).to_string();
                        Ok(Value::String(s))
                    }
                    OracleType::Raw | OracleType::LongRaw => {
                        // RAW/LONG RAW types - return as bytes
                        Ok(Value::Bytes(bytes.to_vec()))
                    }
                    // jnana patch: the IEEE wire form, as text (the same
                    // shape NUMBER arrives in); it was read as UTF-8 bytes.
                    OracleType::BinaryFloat => Ok(Value::String(crate::types::binary_float_text(
                        crate::types::decode_binary_float(&bytes),
                    ))),
                    OracleType::BinaryDouble => Ok(Value::String(crate::types::binary_double_text(
                        crate::types::decode_binary_double(&bytes),
                    ))),
                    OracleType::Date => {
                        // Oracle DATE format - 7 bytes
                        let date = crate::types::decode_oracle_date(&bytes)?;
                        Ok(Value::Date(date))
                    }
                    OracleType::Timestamp | OracleType::TimestampLtz => {
                        // Oracle TIMESTAMP format - 11 bytes (date + fractional seconds)
                        let ts = crate::types::decode_oracle_timestamp(&bytes)?;
                        Ok(Value::Timestamp(ts))
                    }
                    // jnana patch: a region's name (Europe/Paris) is not
                    // known here; decoding it failed the whole call.
                    OracleType::TimestampTz if bytes.len() >= 13 && bytes[11] & 0x80 != 0 => {
                        // The bytes before the zone are the moment in UTC, the
                        // two after them the region's id: its name is the
                        // caller's to find.
                        let utc = Value::Timestamp(crate::types::decode_oracle_timestamp(&bytes[..11])?);
                        let region = (u16::from(bytes[11] & 0x7f) << 6) | u16::from(bytes[12] >> 2);
                        Ok(Value::String(format!("{}{region} {utc}", crate::REGION_MARK)))
                    }
                    OracleType::TimestampTz => {
                        // Oracle TIMESTAMP WITH TIME ZONE - 13 bytes
                        let ts = crate::types::decode_oracle_timestamp(&bytes)?;
                        Ok(Value::Timestamp(ts))
                    }
                    // jnana patch: intervals and BOOLEAN were read as text bytes.
                    OracleType::IntervalYm => Ok(crate::types::interval_ym_text(&bytes)
                        .map_or_else(|| undecodable("INTERVAL YEAR TO MONTH"), Value::String)),
                    OracleType::IntervalDs => Ok(crate::types::interval_ds_text(&bytes, col.scale)
                        .map_or_else(|| undecodable("INTERVAL DAY TO SECOND"), Value::String)),
                    OracleType::Boolean => Ok(Value::String(if bytes.last() == Some(&1) { "true" } else { "false" }.into())),
                    // jnana patch: a type with no decoder never passes its
                    // bytes off as a value.
                    _ => Ok(undecodable(col.type_name.as_deref().unwrap_or("value"))),
                }
            }
        }
    }

    /// Parse a REF CURSOR value from the buffer
    ///
    /// Per Python base.pyx lines 1038-1046:
    /// - Skip 1 byte (length indicator - fixed value)
    /// - Read describe info (column metadata for the cursor)
    /// - Read cursor_id (UB2)
    fn parse_cursor_value(&self, buf: &mut ReadBuffer, caps: &Capabilities) -> Result<Value> {
        use crate::types::RefCursor;

        // Skip length indicator (fixed value for cursors)
        let _length = buf.read_u8()?;

        // Read column metadata for this cursor
        let cursor_columns = self.parse_describe_info(buf, caps.ttc_field_version)?;

        // Read the cursor ID
        let cursor_id = buf.read_ub2()?;

        // Create RefCursor with the metadata
        let ref_cursor = RefCursor::new(cursor_id, cursor_columns);

        Ok(Value::Cursor(ref_cursor))
    }

    /// Parse an Object/Collection value from the buffer
    ///
    /// Object format from Oracle (per Python packet.pyx read_dbobject):
    /// - UB4: type OID length, then type OID bytes if > 0
    /// - UB4: OID length, then OID bytes if > 0
    /// - UB4: snapshot length, then snapshot bytes if > 0 (discarded)
    /// - UB2: version (skip)
    /// - UB4: packed data length
    /// - UB2: flags (skip)
    /// - Bytes: packed data (pickle format)
    fn parse_object_value(&self, buf: &mut ReadBuffer, col: &ColumnInfo) -> Result<Value> {
        use crate::dbobject::{CollectionType, DbObject, DbObjectType};
        use crate::types::decode_collection;

        // Read type OID. jnana patch: the bytes after each length carry
        // their own length byte (python-oracledb's read_dbobject).
        if buf.read_ub4()? > 0 {
            buf.read_bytes_with_length()?;
        }

        // Read OID
        if buf.read_ub4()? > 0 {
            buf.read_bytes_with_length()?;
        }

        // Read and discard snapshot
        let snapshot_len = buf.read_ub4()?;
        if snapshot_len > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // Skip version (length-prefixed UB2)
        let _version = buf.read_ub2()?;

        // Read packed data length
        let data_len = buf.read_ub4()?;

        // Skip flags (length-prefixed UB2)
        let _flags = buf.read_ub2()?;

        if data_len == 0 {
            return Ok(Value::Null);
        }

        // Read packed data (chunked format like other byte sequences)
        let packed_data = buf.read_bytes_with_length()?;

        match packed_data {
            None => Ok(Value::Null),
            Some(data) if data.is_empty() => Ok(Value::Null),
            Some(data) => {
                // Create a placeholder type based on column info
                let type_name = col.type_name.clone().unwrap_or_else(|| "UNKNOWN".to_string());

                // Try to determine if this is a collection based on the pickle data
                // The first byte contains flags - check for IS_COLLECTION (0x08)
                let is_collection = !data.is_empty() && (data[0] & 0x08) != 0;

                if is_collection {
                    // Get element type from column info or default to VARCHAR
                    let element_type = col.element_type.unwrap_or(crate::constants::OracleType::Varchar);

                    // Determine collection type from pickle flags
                    // Collection flags are after header - but we'll default for now
                    let collection_type = CollectionType::Varray;

                    let obj_type = DbObjectType::collection(
                        &col.type_schema.clone().unwrap_or_default(),
                        &type_name,
                        collection_type,
                        element_type,
                    );

                    match decode_collection(&obj_type, &data) {
                        Ok(collection) => Ok(Value::Collection(collection)),
                        Err(e) => {
                            tracing::warn!("Failed to decode collection: {}, data: {:02x?}", e, &data[..std::cmp::min(20, data.len())]);
                            // Return raw bytes as fallback
                            Ok(Value::Bytes(data))
                        }
                    }
                } else {
                    // Regular object type - not yet fully implemented
                    let mut obj = DbObject::new(&type_name);
                    // Store raw pickle data for later inspection
                    obj.set("_raw_data", Value::Bytes(data));
                    Ok(Value::Collection(obj))
                }
            }
        }
    }

    /// Parse a LOB column value from the buffer
    ///
    /// LOB format from Oracle (per Python's read_lob_with_length):
    /// - UB4: num_bytes (indicator that LOB data follows)
    /// - If num_bytes > 0:
    ///   - For non-BFILE: UB8 size, UB4 chunk_size
    ///   - Bytes: LOB locator (chunked format)
    ///
    /// The actual LOB content must be fetched separately using LOB operations.
    /// For JSON columns, the data is OSON-encoded and decoded directly.
    /// For VECTOR columns, the data is decoded from Oracle's vector binary format.
    fn parse_lob_value(&self, buf: &mut ReadBuffer, col: &ColumnInfo) -> Result<Value> {
        use crate::constants::OracleType;
        use crate::types::{decode_vector, OsonDecoder};

        // Read length indicator
        let num_bytes = buf.read_ub4()?;

        if num_bytes == 0 {
            // jnana patch: a JSON column that is SQL NULL is NULL, not the
            // JSON value `null` (which arrives as OSON data).
            // For VECTOR, null is Value::Null
            if col.oracle_type == OracleType::Json || col.is_json || col.oracle_type == OracleType::Vector {
                return Ok(Value::Null);
            }
            return Ok(Value::Lob(LobValue::Null));
        }

        // For BFILE, there's no size/chunk_size metadata
        let (size, chunk_size) = if col.oracle_type == OracleType::Bfile {
            (0u64, 0u32)
        } else {
            // Read LOB size and chunk size
            let size = buf.read_ub8()?;
            let chunk_size = buf.read_ub4()?;
            (size, chunk_size)
        };

        // Read LOB data (could be locator or inline data depending on size)
        let data_bytes = buf.read_bytes_with_length()?;

        // Handle JSON columns - decode OSON format
        // JSON is sent as a LOB with prefetched data + a LOB locator that must be consumed
        if col.oracle_type == OracleType::Json || col.is_json {
            // Read and discard the LOB locator
            let _locator = buf.read_bytes_with_length()?;

            if let Some(data) = data_bytes {
                if !data.is_empty() {
                    // Decode OSON to JSON
                    match OsonDecoder::decode(bytes::Bytes::from(data)) {
                        Ok(json_value) => return Ok(Value::Json(json_value)),
                        Err(e) => {
                            tracing::warn!("Failed to decode OSON: {}", e);
                            // jnana patch: not shown as the JSON value null.
                            return Ok(undecodable("JSON"));
                        }
                    }
                }
            }
            // jnana patch: the same when no data came with a value.
            return Ok(undecodable("JSON"));
        }

        // Handle VECTOR columns - decode vector binary format
        if col.oracle_type == OracleType::Vector {
            // Read and discard LOB locator (not needed for VECTOR)
            let _locator = buf.read_bytes_with_length()?;

            if let Some(data) = data_bytes {
                if !data.is_empty() {
                    match decode_vector(&data) {
                        Ok(vector) => return Ok(Value::Vector(vector)),
                        Err(e) => {
                            tracing::warn!("Failed to decode VECTOR: {}", e);
                            // jnana patch: not shown as NULL.
                            return Ok(undecodable("VECTOR"));
                        }
                    }
                }
            }
            return Ok(undecodable("VECTOR"));
        }

        // Create a LOB locator for fetching the data later
        if let Some(locator_data) = data_bytes {
            if !locator_data.is_empty() {
                let locator = LobLocator::new(
                    bytes::Bytes::from(locator_data),
                    size,
                    chunk_size,
                    col.oracle_type,
                    col.csfrm,
                );
                return Ok(Value::Lob(LobValue::locator(locator)));
            }
        }

        // If we have size but no locator, it might be an empty LOB
        if size == 0 {
            return Ok(Value::Lob(LobValue::Empty));
        }

        // Empty LOB (shouldn't normally reach here)
        Ok(Value::Lob(LobValue::Empty))
    }

    /// Parse error info message and extract cursor_id
    /// Format per Python's _process_error_info in base.pyx
    fn parse_error_info(&self, buf: &mut ReadBuffer) -> Result<(u32, Option<String>, u16)> {
        // End of call status
        let _call_status = buf.read_ub4()?;
        // End to end seq#
        buf.skip_ub2()?;
        // Current row number
        buf.skip_ub4()?;
        // Error number (short form)
        buf.skip_ub2()?;
        // Array elem error
        buf.skip_ub2()?;
        // Array elem error
        buf.skip_ub2()?;
        // Cursor ID
        let cursor_id = buf.read_ub2()?;
        self.last_cursor_id.store(cursor_id, Ordering::Relaxed); // jnana patch
        // Error position
        let _error_pos = buf.read_sb2()?;
        // SQL type (19c and earlier)
        buf.skip_ub1()?;
        // Fatal?
        buf.skip_ub1()?;
        // Flags
        buf.skip_ub1()?;
        // User cursor options
        buf.skip_ub1()?;
        // UPI parameter
        buf.skip_ub1()?;
        // Flags (second): warning flags; 0x20 = success with compilation
        // errors (jnana patch 27).
        let warning_flags = buf.read_ub1()?;
        self.compile_warning.store(warning_flags & 0x20 != 0, Ordering::Relaxed);
        // Rowid (rba, partition_id, skip 1, block_num, slot_num)
        buf.skip_ub4()?; // rba
        buf.skip_ub2()?; // partition_id
        buf.skip_ub1()?; // skip
        buf.skip_ub4()?; // block_num
        buf.skip_ub2()?; // slot_num
        // OS error
        buf.skip_ub4()?;
        // Statement number
        buf.skip_ub1()?;
        // Call number
        buf.skip_ub1()?;
        // Padding
        buf.skip_ub2()?;
        // Success iters
        buf.skip_ub4()?;
        // oerrdd (logical rowid)
        let oerrdd_len = buf.read_ub4()?;
        if oerrdd_len > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // Batch error codes array
        let num_batch_errors = buf.read_ub2()?;
        if num_batch_errors > 0 {
            buf.skip_ub1()?;  // first byte
            for _ in 0..num_batch_errors {
                buf.skip_ub2()?;  // error code
            }
        }

        // Batch error row offset array
        let num_offsets = buf.read_ub4()?;
        if num_offsets > 0 {
            buf.skip_ub1()?;  // first byte
            for _ in 0..num_offsets {
                buf.skip_ub4()?;  // offset
            }
        }

        // Batch error messages array
        let num_batch_msgs = buf.read_ub2()?;
        if num_batch_msgs > 0 {
            buf.skip_ub1()?;  // packed size
            for _ in 0..num_batch_msgs {
                buf.skip_ub2()?;  // chunk length
                buf.read_string_with_length()?;  // message
                buf.skip(2)?;  // end marker
            }
        }

        // Extended error number (UB4)
        let error_code = buf.read_ub4()?;
        // Row count (UB8)
        let _row_count = buf.read_ub8()?;

        // Fields added in Oracle Database 20c, as in parse_error_info_with_rowcount
        // (jnana patch: without these the message text was read from the wrong offset).
        self.skip_20c_error_fields(buf)?;

        // Error message
        let error_msg = if error_code != 0 {
            buf.read_string_with_length()?.map(|s| s.trim().to_string())
        } else {
            None
        };

        Ok((error_code, error_msg, cursor_id))
    }

    /// Parse error response packet (received after marker reset)
    fn parse_error_response(&self, payload: &[u8]) -> Result<QueryResult> {
        if payload.len() < 3 {
            return Err(Error::Protocol("Error response too short".to_string()));
        }

        let mut buf = ReadBuffer::from_slice(payload);

        // Skip data flags
        buf.skip(2)?;

        // The error (4), and what may stand before it (jnana patch 50): a
        // shared server puts a piggyback there.
        let mut msg_type = buf.read_u8()?;
        while msg_type != MessageType::Error as u8 {
            if msg_type == MessageType::Parameter as u8 {
                self.parse_return_parameters(&mut buf)?;
            } else if read_aside(msg_type, &mut buf)? == Aside::End {
                return Err(Error::Protocol("Oracle's error response ended without the error".to_string()));
            }
            msg_type = buf.read_u8()?;
        }

        {
            // Parse error info per Python's _process_error_info
            let _call_status = buf.read_ub4()?;  // end of call status
            buf.skip_ub2()?;  // end to end seq#
            buf.skip_ub4()?;  // current row number
            buf.skip_ub2()?;  // error number (short form)
            buf.skip_ub2()?;  // array elem error
            buf.skip_ub2()?;  // array elem error
            let cursor_id = buf.read_ub2()?;  // cursor id
            self.last_cursor_id.store(cursor_id, Ordering::Relaxed); // jnana patch
            let _error_pos = buf.read_sb2()?;  // error position
            buf.skip_ub1()?;  // sql type (19c and earlier)
            buf.skip_ub1()?;  // fatal?
            buf.skip_ub1()?;  // flags
            buf.skip_ub1()?;  // user cursor options
            buf.skip_ub1()?;  // UPI parameter
            buf.skip_ub1()?;  // flags

            // Rowid (rba, partition_id, skip 1, block_num, slot_num)
            buf.skip_ub4()?; // rba
            buf.skip_ub2()?; // partition_id
            buf.skip_ub1()?; // skip
            buf.skip_ub4()?; // block_num
            buf.skip_ub2()?; // slot_num

            buf.skip_ub4()?;  // OS error
            buf.skip_ub1()?;  // statement number
            buf.skip_ub1()?;  // call number
            buf.skip_ub2()?;  // padding
            buf.skip_ub4()?;  // success iters

            // oerrdd (logical rowid)
            let oerrdd_len = buf.read_ub4()?;
            if oerrdd_len > 0 {
                buf.skip_raw_bytes_chunked()?;
            }

            // batch error codes array
            let num_batch_errors = buf.read_ub2()?;
            if num_batch_errors > 0 {
                // Skip batch error data - we don't process it for now
                buf.skip_ub1()?;  // first byte
                for _ in 0..num_batch_errors {
                    buf.skip_ub2()?;  // error code
                }
            }

            // batch error row offset array
            let num_offsets = buf.read_ub4()?;
            if num_offsets > 0 {
                buf.skip_ub1()?;  // first byte
                for _ in 0..num_offsets {
                    buf.skip_ub4()?;  // offset
                }
            }

            // batch error messages array
            let num_batch_msgs = buf.read_ub2()?;
            if num_batch_msgs > 0 {
                // Skip batch error messages
                buf.skip_ub1()?;  // packed size
                for _ in 0..num_batch_msgs {
                    buf.skip_ub2()?;  // chunk length
                    buf.read_string_with_length()?;  // message
                    buf.skip(2)?;  // end marker
                }
            }

            // Extended error number (UB4)
            let error_num = buf.read_ub4()?;
            let _row_count = buf.read_ub8()?;  // row number (extended)
            // Fields added in Oracle Database 20c (jnana patch, as in
            // parse_error_info_with_rowcount).
            self.skip_20c_error_fields(&mut buf)?;

            // Read error message
            let error_msg = if error_num != 0 {
                buf.read_string_with_length()?.map(|s| s.trim().to_string())
            } else {
                None
            };

            return Err(Error::OracleError {
                code: error_num,
                message: error_msg.unwrap_or_else(|| format!("ORA-{:05}", error_num)),
            });
        }
    }

    /// Parse DML response to extract rows affected
    fn parse_dml_response(&self, payload: &[u8], caps: &Capabilities) -> Result<QueryResult> {
        if payload.len() < 3 {
            return Err(Error::Protocol("DML response too short".to_string()));
        }

        let mut buf = ReadBuffer::from_slice(payload);

        // Skip data flags
        buf.skip(2)?;

        let mut rows_affected: u64 = 0;
        let mut cursor_id: u16 = 0;
        let mut end_of_response = false;
        // jnana patch: every call ends with the Error (4) message, its
        // end-of-call status; a response without one is not a success.
        let mut call_status = false;

        // Process messages until end_of_response or out of data
        // Note: If supports_end_of_response is true, we must continue until msg type 29
        while !end_of_response && buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // Error (4) - may contain error or success info
                x if x == MessageType::Error as u8 => {
                    let (error_code, error_msg, cid, row_count) = self.parse_error_info_with_rowcount(&mut buf)?;
                    call_status = true;
                    cursor_id = cid;
                    rows_affected = row_count;
                    if error_code != 0 && error_code != 1403 {
                        return Err(Error::OracleError {
                            code: error_code,
                            message: error_msg.unwrap_or_default(),
                        });
                    }
                    // Only end if server doesn't support end_of_response
                    // Otherwise, continue until we get msg type 29
                }

                // Parameter (8) - return parameters
                x if x == MessageType::Parameter as u8 => {
                    self.parse_return_parameters(&mut buf)?;
                }

                // BitVector (21)
                21 => {
                    let _num_columns_sent = buf.read_ub2()?;
                    // No columns for DML, but read the byte if present
                    if buf.remaining() > 0 {
                        let _byte = buf.read_u8()?;
                    }
                }

                // ImplicitResultset (27), DBMS_SQL.RETURN_RESULT from a
                // block or a CALL (jnana patch 34): it was skipped byte by
                // byte, its bytes read as messages.
                x if x == MessageType::ImplicitResultset as u8 => {
                    let results = self.parse_implicit_results(&mut buf, caps)?.results;
                    if let Ok(mut held) = self.implicit_results.lock() {
                        *held = results;
                    }
                }

                other => match read_aside(other, &mut buf)? {
                    Aside::CallStatus => call_status = true,
                    Aside::End => end_of_response = true,
                    Aside::Read => {}
                },
            }
        }

        if !call_status {
            return Err(Error::Protocol(
                "Oracle's response ended without the call's status (it was cancelled or failed)".to_string(),
            ));
        }

        Ok(QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            rows_affected,
            has_more_rows: false,
            cursor_id,
        })
    }

    /// Parse error info and return (error_code, error_msg, cursor_id, row_count)
    fn parse_error_info_with_rowcount(&self, buf: &mut ReadBuffer) -> Result<(u32, Option<String>, u16, u64)> {
        // End of call status
        let _call_status = buf.read_ub4()?;
        // End to end seq#
        buf.skip_ub2()?;
        // Current row number
        buf.skip_ub4()?;
        // Error number (short form)
        buf.skip_ub2()?;
        // Array elem error
        buf.skip_ub2()?;
        // Array elem error
        buf.skip_ub2()?;
        // Cursor ID
        let cursor_id = buf.read_ub2()?;
        self.last_cursor_id.store(cursor_id, Ordering::Relaxed); // jnana patch
        // Error position
        let _error_pos = buf.read_sb2()?;
        // SQL type (19c and earlier)
        buf.skip_ub1()?;
        // Fatal?
        buf.skip_ub1()?;
        // Flags
        buf.skip_ub1()?;
        // User cursor options
        buf.skip_ub1()?;
        // UPI parameter
        buf.skip_ub1()?;
        // Flags (second): warning flags; 0x20 = success with compilation
        // errors (jnana patch 27).
        let warning_flags = buf.read_ub1()?;
        self.compile_warning.store(warning_flags & 0x20 != 0, Ordering::Relaxed);
        // Rowid (rba, partition_id, skip 1, block_num, slot_num)
        buf.skip_ub4()?; // rba
        buf.skip_ub2()?; // partition_id
        buf.skip_ub1()?; // skip
        buf.skip_ub4()?; // block_num
        buf.skip_ub2()?; // slot_num
        // OS error
        buf.skip_ub4()?;
        // Statement number
        buf.skip_ub1()?;
        // Call number
        buf.skip_ub1()?;
        // Padding
        buf.skip_ub2()?;
        // Success iters
        buf.skip_ub4()?;
        // oerrdd (logical rowid)
        let oerrdd_len = buf.read_ub4()?;
        if oerrdd_len > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // Batch error codes array
        let num_batch_errors = buf.read_ub2()?;
        if num_batch_errors > 0 {
            buf.skip_ub1()?;  // first byte
            for _ in 0..num_batch_errors {
                buf.skip_ub2()?;  // error code
            }
        }

        // Batch error row offset array
        let num_offsets = buf.read_ub4()?;
        if num_offsets > 0 {
            buf.skip_ub1()?;  // first byte
            for _ in 0..num_offsets {
                buf.skip_ub4()?;  // offset
            }
        }

        // Batch error messages array
        let num_batch_msgs = buf.read_ub2()?;
        if num_batch_msgs > 0 {
            buf.skip_ub1()?;  // packed size
            for _ in 0..num_batch_msgs {
                buf.skip_ub2()?;  // chunk length
                buf.read_string_with_length()?;  // message
                buf.skip(2)?;  // end marker
            }
        }

        // Extended error number (UB4)
        let error_code = buf.read_ub4()?;
        // Row count (UB8) - this is the rows affected!
        let row_count = buf.read_ub8()?;

        // Fields added in Oracle Database 20c
        self.skip_20c_error_fields(buf)?;

        // Error message
        let error_msg = if error_code != 0 {
            buf.read_string_with_length()?.map(|s| s.trim().to_string())
        } else {
            None
        };

        Ok((error_code, error_msg, cursor_id, row_count))
    }

    /// Skip the two error-info fields added in Oracle Database 20c (sql type,
    /// server checksum), which only servers with TTC field version >= 20.1
    /// send (jnana patch). They were skipped unconditionally, so on 19c and
    /// earlier every response was read 2 bytes too far: the parser ran out of
    /// data ("buffer underflow") and the multi-packet reader then waited
    /// forever for a packet the server never sends. Same rule as
    /// python-oracledb's `_process_error_info`.
    fn skip_20c_error_fields(&self, buf: &mut ReadBuffer) -> Result<()> {
        if self.ttc_field_version.load(Ordering::Relaxed)
            >= crate::constants::ccap_value::FIELD_VERSION_20_1
        {
            buf.skip_ub4()?; // sql_type
            buf.skip_ub4()?; // server_checksum
        }
        Ok(())
    }

    /// Parse describe info from response to extract column metadata
    ///
    /// Per Python's _process_describe_info, the format is:
    /// - UB4: max row size (skip)
    /// - UB4: number of columns
    /// - If num_columns > 0: UB1 (skip one byte)
    /// - For each column: metadata fields
    /// - After columns: current date, dcb flags, etc.
    fn parse_describe_info(&self, buf: &mut ReadBuffer, ttc_field_version: u8) -> Result<Vec<ColumnInfo>> {
        use crate::constants::ccap_value;

        // Skip max row size
        buf.skip_ub4()?;

        // Read number of columns
        let num_columns = buf.read_ub4()? as usize;
        if num_columns == 0 {
            return Ok(Vec::new());
        }

        // Skip one byte if we have columns
        buf.skip_ub1()?;

        let mut columns = Vec::with_capacity(num_columns);

        for _col_idx in 0..num_columns {

            // Parse column metadata per Python's _process_metadata
            let ora_type_num = buf.read_u8()?;
            buf.skip_ub1()?; // flags
            let precision = buf.read_u8()?; // precision as SB1
            let scale = buf.read_u8()?; // scale as SB1
            let buffer_size = buf.read_ub4()?;

            buf.skip_ub4()?; // max_num_array_elements
            buf.skip_ub8()?; // cont_flags
            // OID (object columns). jnana patch: a UB4 length, then the
            // length-prefixed bytes.
            if buf.read_ub4()? > 0 {
                buf.read_bytes_with_length()?;
            }
            buf.skip_ub2()?; // version
            buf.skip_ub2()?; // charset_id
            // jnana patch: kept (was discarded, so every column had csfrm 0):
            // CLOB vs NCLOB for clobs_as_long, and the defines send it back.
            let csfrm = buf.read_u8()?; // charset form
            let max_size = buf.read_ub4()?;

            // For TTC field version >= 12.2 (8), skip oaccolid
            if ttc_field_version >= ccap_value::FIELD_VERSION_12_2 {
                buf.skip_ub4()?; // oaccolid
            }

            let _nulls_allowed = buf.read_u8()?;
            buf.skip_ub1()?; // v7 length of name
            let name = buf.read_string_with_ub4_length()?.unwrap_or_default();
            // jnana patch: the type's names are kept (object columns).
            let type_schema = buf.read_string_with_ub4_length()?; // schema
            let type_name = buf.read_string_with_ub4_length()?; // type_name
            buf.skip_ub2()?; // column position
            buf.skip_ub4()?; // uds_flags

            // For TTC field version >= 23.1 (17), read domain fields
            if ttc_field_version >= ccap_value::FIELD_VERSION_23_1 {
                let _domain_schema = buf.read_string_with_ub4_length()?;
                let _domain_name = buf.read_string_with_ub4_length()?;
            }

            // For TTC field version >= 20 (23.1_EXT_3), read annotations
            if ttc_field_version >= 20 {
                let num_annotations = buf.read_ub4()?;
                if num_annotations > 0 {
                    buf.skip_ub1()?;
                    // Read the actual annotations count (yes, it's read twice in Python)
                    let actual_num = buf.read_ub4()?;
                    buf.skip_ub1()?;
                    for _ in 0..actual_num {
                        // Skip annotation key and value (both are string with UB4 length)
                        let _key = buf.read_string_with_ub4_length()?;
                        let _value = buf.read_string_with_ub4_length()?;
                        buf.skip_ub4()?; // flags per annotation
                    }
                    buf.skip_ub4()?; // final flags
                }
            }

            // For TTC field version >= 24 (23.4), read vector fields
            if ttc_field_version >= ccap_value::FIELD_VERSION_23_4 {
                buf.skip_ub4()?; // vector_dimensions
                buf.skip_ub1()?; // vector_format
                buf.skip_ub1()?; // vector_flags
            }

            // Convert data type to OracleType
            let oracle_type = crate::constants::OracleType::try_from(ora_type_num)
                .unwrap_or(crate::constants::OracleType::Unknown);

            let mut col = ColumnInfo::new(&name, oracle_type);
            col.type_schema = type_schema;
            col.type_name = type_name.filter(|n| !n.is_empty());
            if oracle_type == crate::constants::OracleType::Unknown && col.type_name.is_none() {
                col.type_name = Some(format!("type {ora_type_num}"));
            }
            col.data_size = if max_size > 0 { max_size } else { buffer_size };
            // jnana patch 40: kept, for the defines (it was left 0).
            col.buffer_size = buffer_size;
            col.precision = precision as i16;
            col.scale = scale as i16;
            col.csfrm = csfrm;
            columns.push(col);
        }

        // After columns: skip remaining describe info fields
        // Python's _process_describe_info uses:
        //   buf.read_ub4(&num_bytes)
        //   if num_bytes > 0:
        //       buf.skip_raw_bytes_chunked()    # current date
        //   buf.skip_ub4()                      # dcbflag
        //   buf.skip_ub4()                      # dcbmdbz
        //   buf.skip_ub4()                      # dcbmnpr
        //   buf.skip_ub4()                      # dcbmxpr
        //   buf.read_ub4(&num_bytes)
        //   if num_bytes > 0:
        //       buf.skip_raw_bytes_chunked()    # dcbqcky

        // current_date - read UB4 indicator first, then skip chunked bytes if > 0
        let current_date_indicator = buf.read_ub4()?;
        if current_date_indicator > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // dcb* fields as UB4
        buf.skip_ub4()?; // dcbflag
        buf.skip_ub4()?; // dcbmdbz
        buf.skip_ub4()?; // dcbmnpr
        buf.skip_ub4()?; // dcbmxpr

        // dcbqcky - read UB4 indicator first, then skip chunked bytes if > 0
        let dcbqcky_indicator = buf.read_ub4()?;
        if dcbqcky_indicator > 0 {
            buf.skip_raw_bytes_chunked()?;
        }

        // After dcbqcky, the next message (RowHeader) follows directly
        // No additional fields to skip here


        Ok(columns)
    }

    /// Commit the current transaction.
    ///
    /// Makes all changes in the current transaction permanent. After commit,
    /// a new transaction begins automatically.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # use oracle_rs::{Connection, Value};
    /// # async fn example(conn: Connection) -> oracle_rs::Result<()> {
    /// conn.execute("INSERT INTO users (name) VALUES (:1)", &["Alice".into()]).await?;
    /// conn.execute("INSERT INTO users (name) VALUES (:1)", &["Bob".into()]).await?;
    /// conn.commit().await?; // Both inserts are now permanent
    /// # Ok(())
    /// # }
    /// ```
    pub async fn commit(&self) -> Result<()> {
        self.ensure_ready().await?;
        // Use SQL COMMIT statement instead of simple function
        // The simple function protocol triggers BREAK marker + connection close on Oracle Free 23ai
        self.execute("COMMIT", &[]).await?;
        Ok(())
    }

    /// Rollback the current transaction.
    ///
    /// Discards all changes made in the current transaction. After rollback,
    /// a new transaction begins automatically.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # use oracle_rs::{Connection, Value};
    /// # async fn example(conn: Connection) -> oracle_rs::Result<()> {
    /// conn.execute("DELETE FROM users WHERE id = :1", &[1.into()]).await?;
    /// // Oops, wrong user!
    /// conn.rollback().await?; // Delete is undone
    /// # Ok(())
    /// # }
    /// ```
    pub async fn rollback(&self) -> Result<()> {
        self.ensure_ready().await?;
        // Use SQL ROLLBACK statement instead of simple function
        // The simple function protocol triggers BREAK marker + connection close on Oracle Free 23ai
        self.execute("ROLLBACK", &[]).await?;
        Ok(())
    }

    /// Create a savepoint within the current transaction
    ///
    /// Savepoints allow partial rollback of a transaction. You can create multiple
    /// savepoints and rollback to any of them without affecting work done before
    /// that savepoint.
    ///
    /// # Arguments
    /// * `name` - The savepoint name (must be a valid Oracle identifier)
    ///
    /// # Example
    /// ```rust,ignore
    /// conn.execute("INSERT INTO t VALUES (1)", &[]).await?;
    /// conn.savepoint("sp1").await?;
    /// conn.execute("INSERT INTO t VALUES (2)", &[]).await?;
    /// conn.rollback_to_savepoint("sp1").await?; // Undoes the second insert
    /// conn.commit().await?; // Commits only the first insert
    /// ```
    pub async fn savepoint(&self, name: &str) -> Result<()> {
        self.ensure_ready().await?;
        self.execute(&format!("SAVEPOINT {}", name), &[]).await?;
        Ok(())
    }

    /// Rollback to a previously created savepoint
    ///
    /// This undoes all changes made after the savepoint was created, but keeps
    /// the transaction active. Changes made before the savepoint are preserved.
    ///
    /// # Arguments
    /// * `name` - The savepoint name to rollback to
    pub async fn rollback_to_savepoint(&self, name: &str) -> Result<()> {
        self.ensure_ready().await?;
        self.execute(&format!("ROLLBACK TO SAVEPOINT {}", name), &[]).await?;
        Ok(())
    }

    /// Ping the server to check if the connection is still alive.
    ///
    /// This executes a lightweight query (`SELECT 1 FROM DUAL`) to verify
    /// the connection is responsive. Useful for connection health checks
    /// in pooling scenarios.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # use oracle_rs::Connection;
    /// # async fn example(conn: Connection) -> oracle_rs::Result<()> {
    /// if conn.ping().await.is_ok() {
    ///     println!("Connection is alive");
    /// } else {
    ///     println!("Connection is dead");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn ping(&self) -> Result<()> {
        self.ensure_ready().await?;
        // Use SELECT FROM DUAL instead of simple function
        // The simple function protocol triggers BREAK marker + connection close on Oracle Free 23ai
        self.query("SELECT 1 FROM DUAL", &[]).await?;
        Ok(())
    }

    /// Clear the statement cache
    ///
    /// This should be called when recycling a connection in a pool to ensure
    /// that any stale cursor state is cleared. This is useful after errors
    /// or when the connection state may be inconsistent.
    pub async fn clear_statement_cache(&self) {
        let mut inner = self.inner.lock().await;
        if let Some(ref mut cache) = inner.statement_cache {
            cache.clear();
        }
    }

    /// Read data from a LOB (CLOB or BLOB)
    ///
    /// # Arguments
    /// * `locator` - The LOB locator obtained from a query result
    /// * `offset` - Starting position (1-based, in characters for CLOB, bytes for BLOB)
    /// * `amount` - Amount to read (0 for entire LOB)
    ///
    /// # Returns
    /// For CLOB: returns the text content as a String
    /// For BLOB: returns the binary content as bytes
    pub async fn read_lob(&self, locator: &LobLocator) -> Result<LobData> {
        self.ensure_ready().await?;

        // Read the entire LOB starting at offset 1
        let offset = 1u64;
        let amount = locator.size();

        self.read_lob_internal(locator, offset, amount).await
    }

    /// Read a portion of a LOB
    pub async fn read_lob_range(
        &self,
        locator: &LobLocator,
        offset: u64,
        amount: u64,
    ) -> Result<LobData> {
        self.ensure_ready().await?;
        self.read_lob_internal(locator, offset, amount).await
    }

    /// Read a CLOB and return as String
    ///
    /// This is a convenience method for reading CLOB data directly as a String.
    /// Returns an error if the LOB is not a CLOB.
    pub async fn read_clob(&self, locator: &LobLocator) -> Result<String> {
        if locator.is_blob() || locator.is_bfile() {
            return Err(Error::Protocol(
                "Cannot read BLOB/BFILE as string, use read_blob instead".to_string(),
            ));
        }

        let data = self.read_lob(locator).await?;
        match data {
            LobData::String(s) => Ok(s),
            LobData::Bytes(_) => Err(Error::Protocol(
                "Unexpected bytes from CLOB read".to_string(),
            )),
        }
    }

    /// Read a BLOB and return as bytes
    ///
    /// This is a convenience method for reading BLOB data directly as bytes.
    /// Returns an error if the LOB is a CLOB (use read_clob instead).
    pub async fn read_blob(&self, locator: &LobLocator) -> Result<bytes::Bytes> {
        if locator.is_clob() {
            return Err(Error::Protocol(
                "Cannot read CLOB as bytes, use read_clob instead".to_string(),
            ));
        }

        let data = self.read_lob(locator).await?;
        match data {
            LobData::Bytes(b) => Ok(b),
            LobData::String(_) => Err(Error::Protocol(
                "Unexpected string from BLOB read".to_string(),
            )),
        }
    }

    /// Read a LOB in chunks, calling a callback for each chunk
    ///
    /// This is useful for processing large LOBs without loading the entire
    /// content into memory. The callback receives each chunk as it's read.
    ///
    /// # Arguments
    /// * `locator` - The LOB locator
    /// * `chunk_size` - Size of each chunk to read (0 uses the LOB's natural chunk size)
    /// * `callback` - Async function called for each chunk
    ///
    /// # Example
    /// ```ignore
    /// let mut total_size = 0;
    /// conn.read_lob_chunked(&locator, 8192, |chunk| async move {
    ///     match chunk {
    ///         LobData::Bytes(b) => total_size += b.len(),
    ///         LobData::String(s) => total_size += s.len(),
    ///     }
    ///     Ok(())
    /// }).await?;
    /// ```
    pub async fn read_lob_chunked<F, Fut>(
        &self,
        locator: &LobLocator,
        chunk_size: u64,
        mut callback: F,
    ) -> Result<()>
    where
        F: FnMut(LobData) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        self.ensure_ready().await?;

        let total_size = locator.size();
        if total_size == 0 {
            return Ok(());
        }

        // Use LOB's natural chunk size if not specified
        let chunk_size = if chunk_size == 0 {
            self.lob_chunk_size(locator).await?.max(8192) as u64
        } else {
            chunk_size
        };

        let mut offset = 1u64;
        while offset <= total_size {
            let remaining = total_size - offset + 1;
            let amount = std::cmp::min(remaining, chunk_size);

            let chunk = self.read_lob_internal(locator, offset, amount).await?;
            callback(chunk).await?;

            offset += amount;
        }

        Ok(())
    }

    /// Get the optimal chunk size for a LOB
    ///
    /// This returns the chunk size that Oracle recommends for efficient
    /// reading and writing to this LOB.
    pub async fn lob_chunk_size(&self, locator: &LobLocator) -> Result<u32> {
        self.ensure_ready().await?;

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        // Create LOB operation message for get chunk size
        let mut lob_msg = LobOpMessage::new_get_chunk_size(locator);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        // Build and send the request
        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty LOB chunk size response".to_string()));
        }

        // Check for MARKER packet
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        // Parse the amount response (chunk size is returned as amount)
        let parsed = self
            .parse_lob_amount_response(&response[PACKET_HEADER_SIZE..], locator)
            .map(|v| v as u32);
        inner.answered(parsed)
    }

    /// Internal LOB read implementation
    async fn read_lob_internal(
        &self,
        locator: &LobLocator,
        offset: u64,
        amount: u64,
    ) -> Result<LobData> {
        let data = self.read_lob_raw(locator, offset, amount).await?;
        Ok(Self::lob_data(locator, data))
    }

    /// One read of a LOB, as the bytes the server sent.
    async fn read_lob_raw(&self, locator: &LobLocator, offset: u64, amount: u64) -> Result<Vec<u8>> {
        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        // Create LOB operation message for read
        let mut lob_msg = LobOpMessage::new_read(locator, offset, amount);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        // Build and send the request
        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response (may span multiple packets for large LOBs)
        let response = inner.receive_response().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty LOB read response".to_string()));
        }

        // Check for MARKER packet (indicates error)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            // Skip data flags
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        // Parse LOB data response
        let payload = &response[PACKET_HEADER_SIZE..];
        let parsed = self.parse_lob_read_response(payload, locator);
        inner.answered(parsed)
    }

    /// Parse LOB read response
    fn parse_lob_read_response(&self, payload: &[u8], locator: &LobLocator) -> Result<Vec<u8>> {
        use crate::buffer::ReadBuffer;

        let mut buf = ReadBuffer::from_slice(payload);

        // Skip data flags
        buf.skip(2)?;

        let mut lob_data: Option<Vec<u8>> = None;

        // Process messages until end of response
        while buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // LobData message (14)
                x if x == MessageType::LobData as u8 => {
                    // Read LOB data with length
                    let data = buf.read_raw_bytes_chunked()?;
                    lob_data = Some(data);
                }

                // Parameter return (8) - contains updated locator and amount
                x if x == MessageType::Parameter as u8 => {
                    // Skip the updated locator (same length as original)
                    let locator_len = locator.locator_bytes().len();
                    buf.skip(locator_len)?;

                    // Read back the amount (ub8)
                    let _returned_amount = buf.read_ub8()?;
                }

                // Error/Status message (4) - code 0 means success
                x if x == MessageType::Error as u8 => {
                    // Parse error info - code 0 means success
                    if let Ok((code, msg, _)) = self.parse_error_info(&mut buf) {
                        if code != 0 {
                            let message = msg.unwrap_or_else(|| "LOB error".to_string());
                            return Err(Error::OracleError { code, message });
                        }
                        // code 0 = success, continue processing
                    }
                }

                other => {
                    if read_aside(other, &mut buf)? == Aside::End {
                        break;
                    }
                }
            }
        }

        // An empty LOB sends no data.
        Ok(lob_data.unwrap_or_default())
    }

    /// The LOB's bytes as text or bytes, by its type.
    fn lob_data(locator: &LobLocator, data: Vec<u8>) -> LobData {
        if locator.is_blob() || locator.is_bfile() {
            LobData::Bytes(bytes::Bytes::from(data))
        } else {
            // CLOB / NCLOB (jnana patch 40: NCLOB is UTF-16)
            LobData::String(locator.decode_text(&data))
        }
    }

    /// jnana patch 42: the whole LOB, read `piece` units (bytes of a BLOB,
    /// characters of a CLOB) at a time and decoded once, so that a character
    /// two pieces share is whole. One response holding a large LOB is parsed
    /// again for every packet of it, which grows with the square of its size.
    pub async fn read_lob_pieces(&self, locator: &LobLocator, piece: u64) -> Result<LobData> {
        self.ensure_ready().await?;
        let size = locator.size();
        let binary = locator.is_blob() || locator.is_bfile();
        let width = if !binary && locator.uses_utf16() { 2 } else { 1 };
        let mut data = Vec::with_capacity(usize::try_from(size.saturating_mul(width)).unwrap_or(0));
        let mut read = 0u64;
        while read < size {
            let got = self.read_lob_raw(locator, read + 1, piece.clamp(1, size - read)).await?;
            let units = if binary || width == 2 {
                got.len() as u64 / width
            } else {
                String::from_utf8_lossy(&got).chars().count() as u64
            };
            if units == 0 {
                return Err(Error::Protocol(format!("LOB read came back short: {read} of {size}")));
            }
            read += units;
            data.extend_from_slice(&got);
        }
        Ok(Self::lob_data(locator, data))
    }

    /// Write data to a LOB
    ///
    /// # Arguments
    /// * `locator` - The LOB locator obtained from a query result
    /// * `offset` - Starting position (1-based, in characters for CLOB, bytes for BLOB)
    /// * `data` - Data to write (bytes for BLOB, UTF-8 encoded bytes for CLOB)
    pub async fn write_lob(&self, locator: &LobLocator, offset: u64, data: &[u8]) -> Result<()> {
        self.ensure_ready().await?;

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;
        let sdu_size = inner.sdu_size as usize;

        // Encode data for CLOB if necessary
        let encoded_data: Vec<u8>;
        let write_data = if locator.is_clob() && locator.uses_utf16() {
            // Convert UTF-8 to UTF-16 BE for CLOB with var length charset
            let text = String::from_utf8_lossy(data);
            encoded_data = text
                .encode_utf16()
                .flat_map(|c| c.to_be_bytes())
                .collect();
            &encoded_data[..]
        } else {
            data
        };

        // Create LOB operation message for write
        let mut lob_msg = LobOpMessage::new_write(locator, offset, write_data);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        // Build message content (without packet header or data flags)
        let message = lob_msg.build_message_only(&inner.capabilities)?;

        // Calculate if this fits in a single packet
        // Single packet max payload = SDU - header (8) - data flags (2)
        let max_single_packet_payload = sdu_size.saturating_sub(PACKET_HEADER_SIZE + 2);

        let is_multi_packet = message.len() > max_single_packet_payload;

        if is_multi_packet {
            // Needs multiple packets - use multi-packet sender
            inner.send_multi_packet(&message, 0).await?;
        } else {
            // Fits in one packet - use standard send
            let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
            inner.send(&request).await?;
        }

        // Receive and parse response
        // Use receive_response() to accumulate all packets until END_OF_RESPONSE.
        // This is necessary because Oracle may send multiple packets for the response,
        // and if we only read one packet, leftover data causes close() to hang.
        let response = inner.receive_response().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty LOB write response".to_string()));
        }

        // Check for MARKER packet (indicates error)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        // Parse response to check for errors
        let parsed = self.parse_lob_simple_response(&response[PACKET_HEADER_SIZE..], locator, false);
        inner.answered(parsed)
    }

    /// Write string data to a CLOB
    pub async fn write_clob(&self, locator: &LobLocator, offset: u64, text: &str) -> Result<()> {
        if locator.is_blob() || locator.is_bfile() {
            return Err(Error::Protocol(
                "Cannot write string to BLOB/BFILE, use write_blob instead".to_string(),
            ));
        }
        self.write_lob(locator, offset, text.as_bytes()).await
    }

    /// Write binary data to a BLOB
    pub async fn write_blob(&self, locator: &LobLocator, offset: u64, data: &[u8]) -> Result<()> {
        if locator.is_clob() {
            return Err(Error::Protocol(
                "Cannot write bytes to CLOB, use write_clob instead".to_string(),
            ));
        }
        self.write_lob(locator, offset, data).await
    }

    /// Get the length of a LOB
    ///
    /// For CLOB: returns length in characters
    /// For BLOB: returns length in bytes
    pub async fn lob_length(&self, locator: &LobLocator) -> Result<u64> {
        self.ensure_ready().await?;

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        // Create LOB operation message for get length
        let mut lob_msg = LobOpMessage::new_get_length(locator);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        // Build and send the request
        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty LOB get_length response".to_string()));
        }

        // Check for MARKER packet (indicates error)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        // Parse response to get the length
        let parsed = self.parse_lob_amount_response(&response[PACKET_HEADER_SIZE..], locator);
        inner.answered(parsed)
    }

    /// Trim a LOB to a specified length
    ///
    /// # Arguments
    /// * `locator` - The LOB locator
    /// * `new_size` - The new size (in characters for CLOB, bytes for BLOB)
    pub async fn lob_trim(&self, locator: &LobLocator, new_size: u64) -> Result<()> {
        self.ensure_ready().await?;

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        // Create LOB operation message for trim
        let mut lob_msg = LobOpMessage::new_trim(locator, new_size);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        // Build and send the request
        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty LOB trim response".to_string()));
        }

        // Check for MARKER packet (indicates error)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        // Parse response to check for errors
        let parsed = self.parse_lob_simple_response(&response[PACKET_HEADER_SIZE..], locator, true);
        inner.answered(parsed)
    }

    /// Create a temporary LOB on the server
    ///
    /// Creates a temporary LOB of the specified type that lives until the connection
    /// is closed or the LOB is explicitly freed.
    ///
    /// # Arguments
    /// * `oracle_type` - The LOB type to create (Clob or Blob)
    ///
    /// # Returns
    /// A `LobLocator` for the newly created temporary LOB
    ///
    /// # Example
    /// ```ignore
    /// use oracle_rs::OracleType;
    ///
    /// let locator = conn.create_temp_lob(OracleType::Clob).await?;
    /// conn.write_clob(&locator, 1, "Hello, World!").await?;
    /// // Now bind the locator to insert into a CLOB column
    /// ```
    pub async fn create_temp_lob(&self, oracle_type: OracleType) -> Result<LobLocator> {
        use crate::buffer::ReadBuffer;

        // Validate oracle_type is a LOB type
        match oracle_type {
            OracleType::Clob | OracleType::Blob => {}
            _ => {
                return Err(Error::Protocol(format!(
                    "create_temp_lob: invalid type {:?}, must be Clob or Blob",
                    oracle_type
                )));
            }
        }

        self.ensure_ready().await?;

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        // Create the CREATE_TEMP message
        let mut lob_msg = LobOpMessage::new_create_temp(oracle_type);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        // Build and send the request
        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        // Receive and parse response
        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty CREATE_TEMP LOB response".to_string()));
        }

        // Check for MARKER packet (indicates error)
        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        // Parse response to extract the locator
        let payload = &response[PACKET_HEADER_SIZE..];
        let mut buf = ReadBuffer::from_slice(payload);
        buf.skip(2)?; // Skip data flags

        let mut locator_bytes: Option<Vec<u8>> = None;

        while buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // Parameter return (8) - contains the populated locator
                x if x == MessageType::Parameter as u8 => {
                    // Read the 40-byte locator (matches the 40 bytes sent in request)
                    let loc_data = buf.read_bytes_vec(40)?;
                    locator_bytes = Some(loc_data);
                    // Skip charset (variable-length ub2) and trailing flags (raw u8)
                    buf.skip_ub2()?;
                    buf.skip(1)?;
                }

                // Error/Status message (4) - code 0 means success
                x if x == MessageType::Error as u8 => {
                    if let Ok((code, msg, _)) = self.parse_error_info(&mut buf) {
                        if code != 0 {
                            let message = msg.unwrap_or_else(|| "CREATE_TEMP LOB error".to_string());
                            return inner.answered(Err(Error::OracleError { code, message }));
                        }
                    }
                }

                // What follows the locator (its amount) isn't read above.
                other if locator_bytes.is_some() && other != MessageType::ServerSidePiggyback as u8 => {
                    if other == MessageType::EndOfResponse as u8 {
                        break;
                    }
                }

                other => {
                    if read_aside(other, &mut buf)? == Aside::End {
                        break;
                    }
                }
            }
        }

        // Create the LobLocator from the returned bytes
        let loc_bytes = locator_bytes.ok_or_else(|| {
            Error::Protocol("CREATE_TEMP LOB response did not contain locator".to_string())
        })?;

        // Create LobLocator with size 0, chunk_size 0 (will be fetched if needed)
        let locator = LobLocator::new(
            bytes::Bytes::from(loc_bytes),
            0,      // size - unknown for new temp LOB
            0,      // chunk_size - unknown, can be fetched later
            oracle_type,
            1,      // csfrm - 1 for CLOB, 0 for BLOB (but we store it on the locator type)
        );

        inner.answered(Ok(locator))
    }

    // ==================== BFILE Operations ====================

    /// Check if a BFILE exists on the server
    ///
    /// Returns true if the file referenced by the BFILE locator exists on the server.
    pub async fn bfile_exists(&self, locator: &LobLocator) -> Result<bool> {
        self.ensure_ready().await?;

        if !locator.is_bfile() {
            return Err(Error::Protocol("bfile_exists called on non-BFILE locator".to_string()));
        }

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        let mut lob_msg = LobOpMessage::new_file_exists(locator);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty BFILE exists response".to_string()));
        }

        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        let parsed = self.parse_lob_bool_response(&response[PACKET_HEADER_SIZE..], locator);
        inner.answered(parsed)
    }

    /// Open a BFILE for reading
    ///
    /// The BFILE must be opened before reading. After reading, close it with bfile_close.
    pub async fn bfile_open(&self, locator: &LobLocator) -> Result<()> {
        self.ensure_ready().await?;

        if !locator.is_bfile() {
            return Err(Error::Protocol("bfile_open called on non-BFILE locator".to_string()));
        }

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        let mut lob_msg = LobOpMessage::new_file_open(locator);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty BFILE open response".to_string()));
        }

        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        let parsed = self.parse_lob_simple_response(&response[PACKET_HEADER_SIZE..], locator, true);
        inner.answered(parsed)
    }

    /// Close a BFILE after reading
    pub async fn bfile_close(&self, locator: &LobLocator) -> Result<()> {
        self.ensure_ready().await?;

        if !locator.is_bfile() {
            return Err(Error::Protocol("bfile_close called on non-BFILE locator".to_string()));
        }

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        let mut lob_msg = LobOpMessage::new_file_close(locator);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty BFILE close response".to_string()));
        }

        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        let parsed = self.parse_lob_simple_response(&response[PACKET_HEADER_SIZE..], locator, false);
        inner.answered(parsed)
    }

    /// Check if a BFILE is currently open
    pub async fn bfile_is_open(&self, locator: &LobLocator) -> Result<bool> {
        self.ensure_ready().await?;

        if !locator.is_bfile() {
            return Err(Error::Protocol("bfile_is_open called on non-BFILE locator".to_string()));
        }

        let mut inner = self.call().await;
        let large_sdu = inner.large_sdu;

        let mut lob_msg = LobOpMessage::new_file_is_open(locator);
        let seq_num = inner.next_sequence_number();
        lob_msg.set_sequence_number(seq_num);

        let request = lob_msg.build_request(&inner.capabilities, large_sdu)?;
        inner.send(&request).await?;

        let response = inner.receive().await?;
        if response.len() <= PACKET_HEADER_SIZE {
            return Err(Error::Protocol("Empty BFILE is_open response".to_string()));
        }

        let packet_type = response[4];
        if packet_type == PacketType::Marker as u8 {
            let error_response = inner.handle_marker_reset(&response).await?;
            let payload = &error_response[PACKET_HEADER_SIZE..];
            let mut buf = crate::buffer::ReadBuffer::from_slice(payload);
            buf.skip(2)?;
            let parsed = self.parse_lob_error(&mut buf);
            return inner.answered(parsed);
        }

        let parsed = self.parse_lob_bool_response(&response[PACKET_HEADER_SIZE..], locator);
        inner.answered(parsed)
    }

    /// Read BFILE data
    ///
    /// This is a convenience method that opens the BFILE if needed, reads all content,
    /// and returns it as bytes. For large BFILEs, consider using read_lob_chunked.
    pub async fn read_bfile(&self, locator: &LobLocator) -> Result<bytes::Bytes> {
        if !locator.is_bfile() {
            return Err(Error::Protocol("read_bfile called on non-BFILE locator".to_string()));
        }

        // Check if file is open, open if needed
        let should_close = if !self.bfile_is_open(locator).await? {
            self.bfile_open(locator).await?;
            true
        } else {
            false
        };

        // Read all data
        let result = self.read_blob(locator).await;

        // Close if we opened it
        if should_close {
            let _ = self.bfile_close(locator).await;
        }

        result
    }

    /// Parse a LOB operation response that returns a boolean (file_exists, is_open)
    fn parse_lob_bool_response(&self, payload: &[u8], locator: &LobLocator) -> Result<bool> {
        use crate::buffer::ReadBuffer;

        let mut buf = ReadBuffer::from_slice(payload);
        buf.skip(2)?; // Skip data flags

        let mut bool_result: bool = false;

        while buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // Parameter return (8) - contains updated locator and bool flag
                x if x == MessageType::Parameter as u8 => {
                    let locator_len = locator.locator_bytes().len();
                    buf.skip(locator_len)?;
                    // Boolean flag is a single byte, > 0 means true
                    let flag = buf.read_u8()?;
                    bool_result = flag > 0;
                }

                // Error/Status message (4) - code 0 means success
                x if x == MessageType::Error as u8 => {
                    if let Ok((code, msg, _)) = self.parse_error_info(&mut buf) {
                        if code != 0 {
                            let message = msg.unwrap_or_else(|| "LOB error".to_string());
                            return Err(Error::OracleError { code, message });
                        }
                    }
                }

                other => {
                    if read_aside(other, &mut buf)? == Aside::End {
                        break;
                    }
                }
            }
        }

        Ok(bool_result)
    }

    /// Parse a simple LOB operation response (write, trim, a BFILE's open
    /// and close). `amount_follows`: the request sent an amount, so the
    /// answer's locator is followed by one.
    fn parse_lob_simple_response(&self, payload: &[u8], locator: &LobLocator, amount_follows: bool) -> Result<()> {
        use crate::buffer::ReadBuffer;

        let mut buf = ReadBuffer::from_slice(payload);
        buf.skip(2)?; // Skip data flags

        while buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // Parameter return (8) - contains updated locator and possibly amount
                x if x == MessageType::Parameter as u8 => {
                    let locator_len = locator.locator_bytes().len();
                    buf.skip(locator_len)?;
                    if amount_follows {
                        buf.read_ub8()?;
                    }
                }

                // Error/Status message (4) - code 0 means success
                x if x == MessageType::Error as u8 => {
                    if let Ok((code, msg, _)) = self.parse_error_info(&mut buf) {
                        if code != 0 {
                            let message = msg.unwrap_or_else(|| "LOB error".to_string());
                            return Err(Error::OracleError { code, message });
                        }
                    }
                }

                other => {
                    if read_aside(other, &mut buf)? == Aside::End {
                        break;
                    }
                }
            }
        }

        Ok(())
    }

    /// Parse a LOB operation response that returns an amount (get_length, get_chunk_size)
    fn parse_lob_amount_response(&self, payload: &[u8], locator: &LobLocator) -> Result<u64> {
        use crate::buffer::ReadBuffer;

        let mut buf = ReadBuffer::from_slice(payload);
        buf.skip(2)?; // Skip data flags

        let mut returned_amount: u64 = 0;

        while buf.remaining() > 0 {
            let msg_type = buf.read_u8()?;

            match msg_type {
                // Parameter return (8) - contains updated locator and amount
                x if x == MessageType::Parameter as u8 => {
                    let locator_len = locator.locator_bytes().len();
                    buf.skip(locator_len)?;
                    returned_amount = buf.read_ub8()?;
                }

                // Error/Status message (4) - code 0 means success
                x if x == MessageType::Error as u8 => {
                    if let Ok((code, msg, _)) = self.parse_error_info(&mut buf) {
                        if code != 0 {
                            let message = msg.unwrap_or_else(|| "LOB error".to_string());
                            return Err(Error::OracleError { code, message });
                        }
                    }
                }

                other => {
                    if read_aside(other, &mut buf)? == Aside::End {
                        break;
                    }
                }
            }
        }

        Ok(returned_amount)
    }

    /// Parse LOB error response
    fn parse_lob_error<T>(&self, buf: &mut crate::buffer::ReadBuffer) -> Result<T> {
        // jnana patch 50: the message's type byte, and what may stand before
        // it (it was read as the start of the error's fields).
        let mut message = buf.read_u8()?;
        while message != MessageType::Error as u8 {
            read_aside(message, buf)?;
            message = buf.read_u8()?;
        }
        // Try to extract error info
        if let Ok((code, msg, _)) = self.parse_error_info(buf) {
            let message = msg.unwrap_or_else(|| "Unknown LOB error".to_string());
            Err(Error::OracleError { code, message })
        } else {
            Err(Error::Protocol("LOB operation failed".to_string()))
        }
    }

    /// Close the connection.
    ///
    /// Sends a logoff message to the server and closes the underlying TCP
    /// connection. After calling close, the connection cannot be reused.
    ///
    /// If the connection is already closed, this method returns `Ok(())`
    /// without doing anything.
    ///
    /// # Note
    ///
    /// Any uncommitted transaction is rolled back by the server when the
    /// connection is closed.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # use oracle_rs::{Config, Connection};
    /// # async fn example() -> oracle_rs::Result<()> {
    /// let config = Config::new("localhost", 1521, "FREEPDB1", "user", "password");
    /// let conn = Connection::connect_with_config(config).await?;
    ///
    /// // Do work...
    /// conn.commit().await?;
    ///
    /// // Explicitly close when done
    /// conn.close().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn close(&self) -> Result<()> {
        if self.closed.swap(true, Ordering::Relaxed) {
            // Already closed
            return Ok(());
        }

        let mut inner = self.inner.lock().await;

        if inner.state == ConnectionState::Ready {
            // Send logoff
            let _ = self.send_simple_function_inner(&mut inner, FunctionCode::Logoff).await;
        }

        inner.state = ConnectionState::Closed;

        // Close the TCP stream
        if let Some(stream) = inner.stream.take() {
            drop(stream);
        }

        Ok(())
    }

    /// Send a marker packet to the server
    /// marker_type: 1=BREAK, 2=RESET, 3=INTERRUPT
    async fn send_marker(&self, inner: &mut ConnectionInner, marker_type: u8) -> Result<()> {
        let mut packet_buf = WriteBuffer::new();

        // Build MARKER packet header
        let packet_len = PACKET_HEADER_SIZE + 3; // Header + 3 bytes payload
        if inner.large_sdu {
            // 4-byte length with large SDU (jnana patch, see the other send_marker).
            packet_buf.write_u32_be(packet_len as u32)?;
        } else {
            packet_buf.write_u16_be(packet_len as u16)?;
            packet_buf.write_u16_be(0)?; // Checksum
        }
        packet_buf.write_u8(PacketType::Marker as u8)?;
        packet_buf.write_u8(0)?; // Flags
        packet_buf.write_u16_be(0)?; // Header checksum

        // Marker payload: [1, 0, marker_type] per Python's _send_marker
        packet_buf.write_u8(1)?;
        packet_buf.write_u8(0)?;
        packet_buf.write_u8(marker_type)?;

        inner.send(&packet_buf.freeze()).await
    }

    async fn send_simple_function_inner(
        &self,
        inner: &mut ConnectionInner,
        function_code: FunctionCode,
    ) -> Result<()> {
        // Build function message
        let mut buf = WriteBuffer::new();

        // Get next sequence number (must be done before sending)
        let seq_num = inner.next_sequence_number();

        // Data flags
        buf.write_u16_be(0)?;
        // Message type: Function
        buf.write_u8(MessageType::Function as u8)?;
        // Function code
        buf.write_u8(function_code as u8)?;
        // Sequence number (tracked per connection)
        buf.write_u8(seq_num)?;

        // Token number (required for TTC field version >= 18, i.e. Oracle 23ai)
        if inner.capabilities.ttc_field_version >= 18 {
            buf.write_ub8(0)?;
        }

        // Build DATA packet
        let data_payload = buf.freeze();
        let mut packet_buf = WriteBuffer::new();
        let packet_len = PACKET_HEADER_SIZE + data_payload.len();
        packet_buf.write_u16_be(packet_len as u16)?;
        packet_buf.write_u16_be(0)?; // Checksum
        packet_buf.write_u8(PacketType::Data as u8)?;
        packet_buf.write_u8(0)?; // Flags
        packet_buf.write_u16_be(0)?; // Header checksum
        packet_buf.write_bytes(&data_payload)?;

        let packet_bytes = packet_buf.freeze();
        inner.send(&packet_bytes).await?;

        // Wait for response
        let response = inner.receive().await?;

        // Check response
        if response.len() <= 4 {
            return Err(Error::Protocol("Response too short".to_string()));
        }

        let packet_type = response[4];

        // MARKER packet (type 12) - need to handle reset protocol
        if packet_type == PacketType::Marker as u8 {
            // Check marker type
            if response.len() >= PACKET_HEADER_SIZE + 3 {
                let marker_type = response[PACKET_HEADER_SIZE + 2];

                // For BREAK marker (1), we need to do the reset protocol
                if marker_type == 1 {
                    // For Logoff, Oracle may send BREAK to indicate "connection closing"
                    // Don't try to do the full reset handshake - just return success
                    if function_code == FunctionCode::Logoff {
                        inner.state = ConnectionState::Closed;
                        return Ok(());
                    }

                    // The BREAK marker means the server is interrupting/breaking the current operation
                    // We MUST complete the reset handshake or the connection will be in a bad state

                    // Send RESET marker to server
                    if let Err(e) = self.send_marker(inner, 2).await {
                        inner.state = ConnectionState::Closed;
                        return Err(e);
                    }

                    // Read and discard packets until we get RESET marker
                    // This follows Python's _reset() logic
                    let mut current_packet_type: u8;
                    loop {
                        match inner.receive().await {
                            Ok(pkt) => {
                                if pkt.len() < PACKET_HEADER_SIZE + 1 {
                                    break;
                                }
                                current_packet_type = pkt[4];

                                if current_packet_type == PacketType::Marker as u8 {
                                    if pkt.len() >= PACKET_HEADER_SIZE + 3 {
                                        let mk_type = pkt[PACKET_HEADER_SIZE + 2];
                                        if mk_type == 2 {
                                            // Got RESET marker, exit this loop
                                            break;
                                        }
                                    }
                                } else {
                                    // Non-marker packet - unexpected during reset wait
                                    break;
                                }
                            }
                            Err(e) => {
                                inner.state = ConnectionState::Closed;
                                return Err(e);
                            }
                        }
                    }

                    // After RESET, continue reading while we still get MARKER packets
                    // Some servers send multiple RESET markers, others send DATA response
                    // Python comment: "some quit immediately" - meaning some servers close
                    // the connection right after the reset handshake
                    loop {
                        match inner.receive().await {
                            Ok(pkt) => {
                                if pkt.len() < PACKET_HEADER_SIZE + 1 {
                                    break;
                                }
                                current_packet_type = pkt[4];

                                if current_packet_type == PacketType::Marker as u8 {
                                    // Another marker, continue reading
                                    continue;
                                }

                                // Got a non-marker packet (probably DATA with error/status)
                                if current_packet_type == PacketType::Data as u8 {
                                    if pkt.len() > PACKET_HEADER_SIZE + 2 {
                                        let msg_type = pkt[PACKET_HEADER_SIZE + 2];
                                        if msg_type == MessageType::Error as u8 {
                                            let payload = &pkt[PACKET_HEADER_SIZE..];
                                            let mut buf = ReadBuffer::from_slice(payload);
                                            buf.skip(2)?; // data flags
                                            buf.skip(1)?; // msg_type
                                            let (error_code, error_msg, _) = self.parse_error_info(&mut buf)?;
                                            if error_code != 0 {
                                                return Err(Error::OracleError {
                                                    code: error_code,
                                                    message: error_msg.unwrap_or_else(|| format!("ORA-{:05}", error_code)),
                                                });
                                            }
                                        }
                                    }
                                }
                                // Exit after processing non-marker packet
                                break;
                            }
                            Err(_) => {
                                // Error reading - connection might be closed
                                // Python comment says "some quit immediately" - meaning some
                                // servers close the connection after BREAK/RESET handshake.
                                // For commit/rollback/logoff, treat this as success since
                                // the operation was processed before the close.
                                if matches!(function_code,
                                    FunctionCode::Logoff |
                                    FunctionCode::Commit |
                                    FunctionCode::Rollback
                                ) {
                                    // The operation succeeded, but the server closed the connection
                                    // Mark connection as closed for future operations
                                    inner.state = ConnectionState::Closed;
                                    return Ok(());
                                }
                                // For other functions, this means connection is broken
                                inner.state = ConnectionState::Closed;
                                // Don't return error for Ping - treat as success
                                if function_code == FunctionCode::Ping {
                                    return Ok(());
                                }
                                return Ok(()); // Conservative approach - treat as success
                            }
                        }
                    }

                    return Ok(());
                }
            }
            // For non-BREAK markers, just return success
            return Ok(());
        }

        // DATA packet (type 6)
        if packet_type == PacketType::Data as u8 {
            // Parse response to check for errors
            if response.len() > PACKET_HEADER_SIZE + 2 {
                let msg_type = response[PACKET_HEADER_SIZE + 2];
                if msg_type == MessageType::Error as u8 {
                    // Parse the error info
                    let payload = &response[PACKET_HEADER_SIZE..];
                    let mut buf = ReadBuffer::from_slice(payload);
                    buf.skip(2)?; // data flags
                    buf.skip(1)?; // msg_type
                    let (error_code, error_msg, _) = self.parse_error_info(&mut buf)?;
                    if error_code != 0 {
                        return Err(Error::OracleError {
                            code: error_code,
                            message: error_msg.unwrap_or_else(|| format!("ORA-{:05}", error_code)),
                        });
                    }
                }
            }
            return Ok(());
        }

        Err(Error::Protocol(format!("Unexpected packet type {} for function call", packet_type)))
    }

    /// Ensure the connection is ready for operations
    async fn ensure_ready(&self) -> Result<()> {
        if self.is_closed() {
            return Err(Error::ConnectionClosed);
        }

        let inner = self.inner.lock().await;
        if inner.state != ConnectionState::Ready {
            return Err(Error::ConnectionNotReady);
        }

        Ok(())
    }
}

/// jnana patch 48: the (host, port) pairs of a redirect's address, in order:
/// `(ADDRESS=(PROTOCOL=TCP)(HOST=node1-vip)(PORT=1521))`, or several in an
/// ADDRESS_LIST.
fn redirect_addresses(address: &str) -> Vec<(String, u16)> {
    // ASCII upper-casing keeps the byte positions.
    let upper = address.to_ascii_uppercase();
    let value = |from: usize, to: usize, key: &str| -> Option<String> {
        let at = from + upper[from..to].find(key)? + key.len();
        let end = at + address[at..to].find(')')?;
        Some(address[at..end].trim().to_string())
    };
    let starts: Vec<usize> = upper.match_indices("(ADDRESS=").map(|(i, _)| i).collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(n, &from)| {
            let to = starts.get(n + 1).copied().unwrap_or(upper.len());
            Some((value(from, to, "(HOST=")?, value(from, to, "(PORT=")?.parse().ok()?))
        })
        .collect()
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Note: Can't do async cleanup in Drop
        // Users should call close() explicitly
        self.closed.store(true, Ordering::Relaxed);
    }
}

/// jnana patch 40: the columns of rows that follow a new describe in the
/// answer to a define. The server sends one when a define changes a column's
/// type (a ROWID asked for as VARCHAR2), and it describes a CLOB as a CLOB
/// although its rows carry the LONG it was defined as: taken as it stood,
/// the LONG text was read as a locator and the call waited for bytes that
/// never came. As python-oracledb's `_adjust_metadata`.
fn redescribed(defined: &[ColumnInfo], described: Vec<ColumnInfo>) -> Vec<ColumnInfo> {
    described
        .into_iter()
        .enumerate()
        .map(|(i, mut col)| match defined.get(i) {
            Some(before) if before.fetch_as_long && col.oracle_type == OracleType::Clob => {
                col.fetch_as_long = true;
                col.csfrm = before.csfrm;
                col
            }
            // Still a ROWID to whoever reads the columns; its rows are text.
            Some(before)
                if matches!(before.oracle_type, OracleType::Rowid | OracleType::Urowid)
                    && col.oracle_type == OracleType::Varchar =>
            {
                ColumnInfo { defined_as_text: true, data_size: col.data_size, ..before.clone() }
            }
            // A type with no number of its own was asked for as text, and
            // is still not one to show.
            Some(before) if before.oracle_type == OracleType::Unknown => before.clone(),
            _ => col,
        })
        .collect()
}

/// jnana patch 40: skips a warning message (15), as python-oracledb's
/// `_process_warning_info` reads it.
fn skip_warning(buf: &mut ReadBuffer) -> Result<()> {
    let number = buf.read_ub2()?;
    let length = buf.read_ub2()?;
    buf.skip_ub2()?; // flags
    if number != 0 && length > 0 {
        buf.read_bytes_with_length()?;
    }
    Ok(())
}

/// What [`read_aside`] read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aside {
    /// Nothing the caller has to act on.
    Read,
    /// The call's status (9).
    CallStatus,
    /// The end of the response (29).
    End,
}

/// jnana patch 50: the one reader of the messages that may stand before or
/// between a response's own, after their type byte: a server-side piggyback
/// (23; a shared server sends one with most answers), a status (9), a
/// warning (15), flush-out-binds (19), the end of the response (29) and a
/// token (33). Every response parser gives it what it doesn't read itself;
/// any other type is [`Error::UnknownMessage`].
pub(crate) fn read_aside(message: u8, buf: &mut ReadBuffer) -> Result<Aside> {
    match message {
        x if x == MessageType::ServerSidePiggyback as u8 => skip_server_side_piggyback(buf)?,
        x if x == MessageType::Status as u8 => {
            buf.read_ub4()?; // call status
            buf.read_ub2()?; // end-to-end sequence number
            return Ok(Aside::CallStatus);
        }
        x if x == MessageType::Warning as u8 => skip_warning(buf)?,
        x if x == MessageType::FlushOutBinds as u8 => {}
        x if x == MessageType::Token as u8 => {
            buf.read_ub8()?;
        }
        x if x == MessageType::EndOfResponse as u8 => return Ok(Aside::End),
        other => return Err(Error::UnknownMessage(other)),
    }
    Ok(Aside::Read)
}

/// Skips a server-side piggyback message (type 23) after its type byte
/// (jnana patch). The server sends one with a response when session state
/// changed, e.g. `ALTER SESSION SET CURRENT_SCHEMA` on 23ai (SESS_RET).
/// Unparsed, its bytes were read as message types: the response desynced
/// and failed with "buffer underflow". Same layout as python-oracledb's
/// `_process_server_side_piggyback`.
fn skip_server_side_piggyback(buf: &mut ReadBuffer) -> Result<()> {
    const QUERY_CACHE_INVALIDATION: u8 = 1;
    const OS_PID_MTS: u8 = 2;
    const TRACE_EVENT: u8 = 3;
    const SESS_RET: u8 = 4;
    const SYNC: u8 = 5;
    const LTXID: u8 = 7;
    const AC_REPLAY_CONTEXT: u8 = 8;
    const EXT_SYNC: u8 = 9;

    fn skip_key_values(buf: &mut ReadBuffer, count: u16) -> Result<()> {
        for _ in 0..count {
            if buf.read_ub2()? > 0 {
                buf.skip_raw_bytes_chunked()?; // key
            }
            if buf.read_ub2()? > 0 {
                buf.skip_raw_bytes_chunked()?; // value
            }
            buf.skip_ub2()?; // flags
        }
        Ok(())
    }

    let opcode = buf.read_ub1()?;
    match opcode {
        LTXID => {
            // jnana patch: a UB4 length, then the LTXID as a length-prefixed
            // (possibly chunked) byte sequence, as python-oracledb reads it.
            if buf.read_ub4()? > 0 {
                buf.skip_raw_bytes_chunked()?;
            }
        }
        QUERY_CACHE_INVALIDATION | TRACE_EVENT => {}
        OS_PID_MTS => {
            buf.read_ub2()?;
            buf.skip_raw_bytes_chunked()?;
        }
        SYNC => {
            buf.skip_ub2()?; // number of DTYs
            buf.skip_ub1()?; // length of DTYs
            let count = buf.read_ub2()?;
            buf.skip_ub1()?; // length
            skip_key_values(buf, count)?;
            buf.skip_ub4()?; // overall flags
        }
        EXT_SYNC => {
            buf.skip_ub2()?;
            buf.skip_ub1()?;
        }
        AC_REPLAY_CONTEXT => {
            buf.skip_ub2()?;
            buf.skip_ub1()?;
            buf.skip_ub4()?; // flags
            buf.skip_ub4()?; // error code
            buf.skip_ub1()?; // queue
            if buf.read_ub4()? > 0 {
                buf.skip_raw_bytes_chunked()?; // replay context
            }
        }
        SESS_RET => {
            buf.skip_ub2()?;
            buf.skip_ub1()?;
            let count = buf.read_ub2()?;
            if count > 0 {
                buf.skip_ub1()?;
                skip_key_values(buf, count)?;
            }
            buf.skip_ub4()?; // session flags
            buf.skip_ub4()?; // session id
            buf.skip_ub2()?; // serial number
        }
        other => {
            return Err(Error::Protocol(format!("unknown server-side piggyback opcode {other}")));
        }
    }
    Ok(())
}

// =============================================================================
// Helper functions for get_type()
// =============================================================================

/// Parse a type name into (schema, name) components
///
/// Handles formats like:
/// - "SCHEMA.TYPE_NAME" -> ("SCHEMA", "TYPE_NAME")
/// - "TYPE_NAME" -> (default_schema, "TYPE_NAME")
fn parse_type_name(type_name: &str, default_schema: &str) -> (String, String) {
    let parts: Vec<&str> = type_name.split('.').collect();
    match parts.len() {
        1 => (default_schema.to_uppercase(), parts[0].to_uppercase()),
        2 => (parts[0].to_uppercase(), parts[1].to_uppercase()),
        _ => {
            // Multiple dots - take first as schema, rest as name
            (parts[0].to_uppercase(), parts[1..].join(".").to_uppercase())
        }
    }
}

/// Convert an Oracle type name from data dictionary to OracleType enum
fn oracle_type_from_name(type_name: &str) -> crate::constants::OracleType {
    use crate::constants::OracleType;

    match type_name.to_uppercase().as_str() {
        "NUMBER" => OracleType::Number,
        "INTEGER" | "INT" | "SMALLINT" => OracleType::Number,
        "FLOAT" | "REAL" | "DOUBLE PRECISION" => OracleType::BinaryDouble,
        "BINARY_FLOAT" => OracleType::BinaryFloat,
        "BINARY_DOUBLE" => OracleType::BinaryDouble,
        "VARCHAR2" | "VARCHAR" | "NVARCHAR2" => OracleType::Varchar,
        "CHAR" | "NCHAR" => OracleType::Char,
        "DATE" => OracleType::Date,
        "TIMESTAMP" => OracleType::Timestamp,
        "TIMESTAMP WITH TIME ZONE" => OracleType::TimestampTz,
        "TIMESTAMP WITH LOCAL TIME ZONE" => OracleType::TimestampLtz,
        "RAW" => OracleType::Raw,
        "BLOB" => OracleType::Blob,
        "CLOB" | "NCLOB" => OracleType::Clob,
        "BOOLEAN" | "PL/SQL BOOLEAN" => OracleType::Boolean,
        "ROWID" | "UROWID" => OracleType::Rowid,
        "XMLTYPE" => OracleType::Varchar, // Treat XMLType as string for now
        _ => OracleType::Varchar, // Default to VARCHAR for unknown types
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::Value;

    /// A single large-SDU DATA packet holding a function message with the
    /// given function code and sequence number, plus some body bytes.
    fn function_packet(function: u8, seq: u8, body: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; PACKET_HEADER_SIZE];
        p[4] = PacketType::Data as u8;
        p.extend_from_slice(&[0, 0]); // data flags
        p.extend_from_slice(&[MessageType::Function as u8, function, seq]);
        p.extend_from_slice(body);
        let len = p.len() as u32;
        p[..4].copy_from_slice(&len.to_be_bytes());
        p
    }

    fn inner_for_piggyback() -> ConnectionInner {
        let mut inner = ConnectionInner::new_with_cache(0);
        inner.large_sdu = true;
        inner.sdu_size = 8192;
        inner.capabilities.ttc_field_version = 12; // Oracle 19c: no token number
        inner.sequence_number = 7;
        inner
    }

    // jnana patch: finished cursors are closed with the next request.
    #[test]
    fn test_close_cursors_piggyback_goes_before_the_function_message() {
        let mut inner = inner_for_piggyback();
        inner.queue_cursor_close(5);
        inner.queue_cursor_close(300);
        inner.queue_cursor_close(5); // queued once
        inner.queue_cursor_close(0); // not a cursor
        assert_eq!(inner.cursors_to_close, vec![5, 300]);

        let request = function_packet(94, 7, &[0xAA, 0xBB]);
        let out = inner.with_close_cursors_piggyback(&request).unwrap().expect("piggyback added");

        let piggyback = [
            MessageType::Piggyback as u8,
            FunctionCode::CloseCursors as u8,
            7,    // takes the request's sequence number
            1,    // pointer
            1, 2, // UB4 count = 2
            1, 5, // UB4 cursor 5
            2, 0x01, 0x2C, // UB4 cursor 300
        ];
        let body = PACKET_HEADER_SIZE + 2;
        assert_eq!(&out[body..body + piggyback.len()], &piggyback);
        // The original function message follows, with the next sequence number.
        assert_eq!(&out[body + piggyback.len()..], &[MessageType::Function as u8, 94, 8, 0xAA, 0xBB]);
        assert_eq!(u32::from_be_bytes([out[0], out[1], out[2], out[3]]) as usize, out.len());
        assert_eq!(inner.sequence_number, 8);
        assert!(inner.cursors_to_close.is_empty());

        // Nothing queued: the request goes out unchanged.
        assert!(inner.with_close_cursors_piggyback(&request).unwrap().is_none());
    }

    #[test]
    fn test_close_cursors_piggyback_has_a_token_number_on_23ai() {
        let mut inner = inner_for_piggyback();
        inner.capabilities.ttc_field_version = 24;
        inner.queue_cursor_close(9);
        let out = inner.with_close_cursors_piggyback(&function_packet(5, 7, &[])).unwrap().unwrap();
        let body = PACKET_HEADER_SIZE + 2;
        // piggyback, close cursors, seq, UB8 token 0, pointer, count 1, cursor 9
        assert_eq!(&out[body..body + 8], &[17, 105, 7, 0, 1, 1, 1, 1]);
        assert_eq!(out[body + 8], 9);
    }

    #[test]
    fn test_close_cursors_piggyback_only_on_single_function_packets() {
        let mut inner = inner_for_piggyback();
        inner.queue_cursor_close(5);

        // Not a function message (e.g. protocol negotiation).
        let mut other = function_packet(94, 7, &[]);
        other[PACKET_HEADER_SIZE + 2] = 1;
        assert!(inner.with_close_cursors_piggyback(&other).unwrap().is_none());

        // Not a DATA packet.
        let mut marker = function_packet(94, 7, &[]);
        marker[4] = PacketType::Marker as u8;
        assert!(inner.with_close_cursors_piggyback(&marker).unwrap().is_none());

        // No room left in the SDU: wait for the next request.
        let full = function_packet(94, 7, &vec![0u8; 8192 - PACKET_HEADER_SIZE - 5]);
        assert_eq!(full.len(), 8192);
        assert!(inner.with_close_cursors_piggyback(&full).unwrap().is_none());

        assert_eq!(inner.cursors_to_close, vec![5]); // still waiting
        assert_eq!(inner.sequence_number, 7);
    }

    #[test]
    fn test_cursors_are_not_queued_when_the_statement_cache_owns_them() {
        let mut inner = ConnectionInner::new_with_cache(20);
        inner.queue_cursor_close(5);
        assert!(inner.cursors_to_close.is_empty());
    }

    // jnana patch: a server that accepts the socket but never answers the
    // CONNECT packet must end in ConnectionTimeout, not an endless wait.
    #[tokio::test]
    async fn test_connect_times_out_when_server_is_silent() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            // Hold the socket open without replying.
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        });

        let limit = std::time::Duration::from_millis(200);
        let config = Config::new("127.0.0.1", port, "SVC", "user", "pass").connect_timeout(limit);
        let started = std::time::Instant::now();
        let result = Connection::connect_with_config(config).await;

        assert!(matches!(result, Err(Error::ConnectionTimeout(d)) if d == limit));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        server.abort();
    }

    // jnana patch 30: a stand-in server on a local socket, and a ready
    // connection to it (no handshake).
    async fn stand_in() -> (Connection, TcpStream) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();
        let mut inner = ConnectionInner::new_with_cache(0);
        inner.stream = Some(OracleStream::Plain(client));
        inner.state = ConnectionState::Ready;
        inner.large_sdu = true;
        inner.capabilities.ttc_field_version = 12;
        let conn = Connection {
            inner: Arc::new(Mutex::new(inner)),
            config: Config::new("127.0.0.1", port, "SVC", "user", "pass"),
            closed: AtomicBool::new(false),
            id: 0,
            break_handle: std::sync::OnceLock::new(),
            break_sent: Default::default(),
            stopped: Default::default(),
            ttc_field_version: AtomicU8::new(12),
            last_cursor_id: AtomicU16::new(0),
            compile_warning: AtomicBool::new(false),
            implicit_results: Default::default(),
        };
        (conn, server)
    }

    async fn read_request(server: &mut TcpStream) {
        let mut header = [0u8; PACKET_HEADER_SIZE];
        server.read_exact(&mut header).await.unwrap();
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let mut rest = vec![0u8; len - PACKET_HEADER_SIZE];
        server.read_exact(&mut rest).await.unwrap();
    }

    /// A DATA packet whose payload is data flags and then `messages`.
    fn answer(messages: &[u8]) -> Vec<u8> {
        let len = PACKET_HEADER_SIZE + 2 + messages.len();
        let mut p = (len as u32).to_be_bytes().to_vec();
        p.extend_from_slice(&[PacketType::Data as u8, 0, 0, 0, 0, 0]);
        p.extend_from_slice(messages);
        p
    }

    /// A call status alone: a DML that succeeded.
    const DONE: [u8; 3] = [MessageType::Status as u8, 0, 0];

    #[tokio::test]
    async fn test_answered_calls_keep_the_connection() {
        let (conn, mut server) = stand_in().await;
        let served = tokio::spawn(async move {
            for _ in 0..2 {
                read_request(&mut server).await;
                server.write_all(&answer(&DONE)).await.unwrap();
            }
            server
        });
        conn.execute("UPDATE t SET a = 1", &[]).await.unwrap();
        conn.execute("UPDATE t SET a = 2", &[]).await.unwrap();
        assert!(!conn.is_closed());
        served.await.unwrap();
    }

    /// Drops `call` while its answer is still to come, then sends that answer
    /// late: the connection is closed, never read for another call.
    async fn cut_by_dropping<T>(conn: &Connection, server: &mut TcpStream, call: impl std::future::Future<Output = T>) {
        let limit = std::time::Duration::from_millis(100);
        assert!(tokio::time::timeout(limit, call).await.is_err(), "still unanswered");
        read_request(server).await;
        assert_eq!(server.read(&mut [0u8; 1]).await.unwrap(), 0, "the server sees the connection end");
        let _ = server.write_all(&answer(&DONE)).await;
        assert!(conn.is_closed());
        assert!(matches!(conn.query("SELECT 1 FROM dual", &[]).await, Err(Error::ConnectionClosed)));
    }

    #[tokio::test]
    async fn test_a_dropped_execute_cuts_the_connection() {
        let (conn, mut server) = stand_in().await;
        cut_by_dropping(&conn, &mut server, conn.execute("UPDATE t SET a = 1", &[])).await;
    }

    #[tokio::test]
    async fn test_a_dropped_fetch_cuts_the_connection() {
        let (conn, mut server) = stand_in().await;
        let columns = vec![ColumnInfo::new("ID", crate::constants::OracleType::Number)];
        cut_by_dropping(&conn, &mut server, conn.fetch_more(1, &columns, 100)).await;
    }

    #[tokio::test]
    async fn test_an_answer_without_the_call_status_cuts_the_connection() {
        let (conn, mut server) = stand_in().await;
        let served = tokio::spawn(async move {
            read_request(&mut server).await;
            server.write_all(&answer(&[MessageType::EndOfResponse as u8])).await.unwrap();
            server
        });
        assert!(conn.execute("UPDATE t SET a = 1", &[]).await.is_err());
        assert!(conn.is_closed());
        served.await.unwrap();
    }

    /// A server-side piggyback (23) with nothing to it: TRACE_EVENT.
    const PIGGYBACK: [u8; 2] = [MessageType::ServerSidePiggyback as u8, 3];

    /// An error message (4) saying ORA-00942, as a server before 20c sends it.
    fn missing_table() -> Vec<u8> {
        // Call status, sequence, row, error number, two array errors,
        // cursor, position; six single bytes; the rowid's five; OS error,
        // statement, call, padding, iterations; no oerrdd, no batch errors.
        let mut m = vec![MessageType::Error as u8];
        m.extend([0; 8 + 6 + 5 + 5 + 4]);
        m.extend([2, 0x03, 0xAE, 0]); // the error number, the row count
        let text = b"ORA-00942: table or view does not exist";
        m.push(text.len() as u8);
        m.extend_from_slice(text);
        m
    }

    // jnana patch 50: what a shared server sends.
    #[tokio::test]
    async fn test_a_piggyback_before_the_status_or_the_error_is_read_past() {
        let (conn, mut server) = stand_in().await;
        let served = tokio::spawn(async move {
            read_request(&mut server).await;
            server.write_all(&answer(&[&PIGGYBACK[..], &DONE[..]].concat())).await.unwrap();
            // An error behind a MARKER: BREAK, the client's RESET, RESET,
            // then the piggyback and the error.
            read_request(&mut server).await;
            server.write_all(&marker(1)).await.unwrap();
            read_request(&mut server).await;
            server.write_all(&marker(2)).await.unwrap();
            server.write_all(&answer(&[&PIGGYBACK[..], &missing_table()[..]].concat())).await.unwrap();
            read_request(&mut server).await;
            server.write_all(&answer(&DONE)).await.unwrap();
            server
        });
        conn.execute("UPDATE t SET a = 1", &[]).await.unwrap();
        let error = conn.query("SELECT * FROM nothing", &[]).await.unwrap_err();
        assert!(matches!(error, Error::OracleError { code: 942, .. }), "{error}");
        assert!(!conn.is_closed());
        conn.execute("UPDATE t SET a = 2", &[]).await.unwrap();
        served.await.unwrap();
    }

    #[tokio::test]
    async fn test_an_unknown_message_fails_the_statement_and_keeps_the_connection() {
        let (conn, mut server) = stand_in().await;
        let served = tokio::spawn(async move {
            read_request(&mut server).await;
            server.write_all(&answer(&[99])).await.unwrap();
            read_request(&mut server).await;
            server.write_all(&answer(&DONE)).await.unwrap();
            server
        });
        let error = conn.execute("UPDATE t SET a = 1", &[]).await.unwrap_err();
        assert!(matches!(error, Error::UnknownMessage(99)), "{error}");
        assert!(!conn.is_closed());
        conn.execute("UPDATE t SET a = 2", &[]).await.unwrap();
        served.await.unwrap();
    }

    #[tokio::test]
    async fn test_an_unknown_message_with_more_to_come_cuts_the_connection() {
        let (conn, mut server) = stand_in().await;
        let served = tokio::spawn(async move {
            read_request(&mut server).await;
            // A full packet with no end flag: where it ends isn't known.
            let mut full = vec![0u8; 8200];
            full[0] = 99;
            server.write_all(&answer(&full)).await.unwrap();
            server
        });
        assert!(conn.execute("UPDATE t SET a = 1", &[]).await.is_err());
        assert!(conn.is_closed());
        served.await.unwrap();
    }

    #[test]
    fn test_the_messages_that_may_stand_between() {
        for (message, body, read) in [
            (9u8, &[0u8, 0][..], Aside::CallStatus),
            (15, &[0, 0, 0][..], Aside::Read),
            (19, &[][..], Aside::Read),
            (23, &[3][..], Aside::Read),
            (29, &[][..], Aside::End),
            (33, &[0][..], Aside::Read),
        ] {
            let data = [body, &[77]].concat();
            let mut buf = ReadBuffer::from_slice(&data);
            assert_eq!(read_aside(message, &mut buf).unwrap(), read, "message {message}");
            assert_eq!(buf.remaining_slice(), &[77], "message {message}");
        }
        let unknown = read_aside(99, &mut ReadBuffer::from_slice(&[]));
        assert!(matches!(unknown, Err(Error::UnknownMessage(99))));
    }

    /// A MARKER packet of `kind` (1 BREAK, 2 RESET).
    fn marker(kind: u8) -> Vec<u8> {
        let mut p = (PACKET_HEADER_SIZE as u32 + 3).to_be_bytes().to_vec();
        p.extend_from_slice(&[PacketType::Marker as u8, 0, 0, 0, 1, 0, kind]);
        p
    }

    // jnana patch 46: a break the server handled after the answer.
    #[tokio::test]
    async fn test_what_is_left_of_a_break_never_reaches_the_next_call() {
        let (conn, mut server) = stand_in().await;
        conn.break_sent.store(true, Ordering::SeqCst);
        let served = tokio::spawn(async move {
            server.write_all(&marker(1)).await.unwrap();
            // The client's RESET.
            read_request(&mut server).await;
            server.write_all(&marker(2)).await.unwrap();
            server.write_all(&answer(&[99])).await.unwrap();
            // Then the next statement, answered as its own.
            read_request(&mut server).await;
            server.write_all(&answer(&DONE)).await.unwrap();
            server
        });
        conn.execute("UPDATE t SET a = 1", &[]).await.unwrap();
        assert!(!conn.is_closed());
        served.await.unwrap();
    }

    #[tokio::test]
    async fn test_a_reset_with_no_error_after_it_keeps_the_connection() {
        let (conn, mut server) = stand_in().await;
        conn.break_sent.store(true, Ordering::SeqCst);
        let served = tokio::spawn(async move {
            server.write_all(&marker(1)).await.unwrap();
            read_request(&mut server).await;
            server.write_all(&marker(2)).await.unwrap();
            read_request(&mut server).await;
            server.write_all(&answer(&DONE)).await.unwrap();
            server
        });
        conn.execute("UPDATE t SET a = 1", &[]).await.unwrap();
        assert!(!conn.is_closed());
        served.await.unwrap();
    }

    #[tokio::test]
    async fn test_a_break_between_two_fetches_stops_the_statement() {
        let (conn, _server) = stand_in().await;
        conn.stopped.store(true, Ordering::SeqCst);
        let columns = [ColumnInfo::new("ID", crate::constants::OracleType::Number)];
        let error = conn.fetch_more(1, &columns, 100).await.unwrap_err();
        assert!(error.to_string().contains("ORA-01013"), "{error}");
        assert!(!conn.is_closed());
    }

    #[test]
    fn test_query_options_default() {
        let opts = QueryOptions::default();
        assert_eq!(opts.prefetch_rows, 100);
        assert_eq!(opts.array_size, 100);
        assert!(!opts.auto_commit);
    }

    #[test]
    fn test_query_result_empty() {
        let result = QueryResult::empty();
        assert!(result.is_empty());
        assert_eq!(result.column_count(), 0);
        assert_eq!(result.row_count(), 0);
        assert!(result.first().is_none());
    }

    #[test]
    fn test_query_result_with_rows() {
        let columns = vec![ColumnInfo::new("ID", crate::constants::OracleType::Number)];
        let rows = vec![Row::new(vec![Value::Integer(1)])];

        let result = QueryResult {
            columns,
            rows,
            rows_affected: 0,
            has_more_rows: false,
            cursor_id: 1,
        };

        assert!(!result.is_empty());
        assert_eq!(result.column_count(), 1);
        assert_eq!(result.row_count(), 1);
        assert!(result.first().is_some());
        assert!(result.column_by_name("ID").is_some());
        assert!(result.column_by_name("id").is_some()); // Case insensitive
        assert_eq!(result.column_index("ID"), Some(0));
    }

    #[test]
    fn test_server_info_default() {
        let info = ServerInfo::default();
        assert!(info.version.is_empty());
        assert_eq!(info.session_id, 0);
    }

    #[test]
    fn test_connection_state_transitions() {
        assert_eq!(ConnectionState::Disconnected, ConnectionState::Disconnected);
        assert_ne!(ConnectionState::Connected, ConnectionState::Ready);
    }

    #[test]
    fn test_query_result_iterator() {
        let rows = vec![
            Row::new(vec![Value::Integer(1)]),
            Row::new(vec![Value::Integer(2)]),
        ];
        let result = QueryResult {
            columns: vec![],
            rows,
            rows_affected: 0,
            has_more_rows: false,
            cursor_id: 0,
        };

        let collected: Vec<_> = result.iter().collect();
        assert_eq!(collected.len(), 2);
    }

    #[test]
    fn test_query_result_into_iterator() {
        let rows = vec![
            Row::new(vec![Value::Integer(1)]),
            Row::new(vec![Value::Integer(2)]),
        ];
        let result = QueryResult {
            columns: vec![],
            rows,
            rows_affected: 0,
            has_more_rows: false,
            cursor_id: 0,
        };

        let collected: Vec<Row> = result.into_iter().collect();
        assert_eq!(collected.len(), 2);
    }

    #[test]
    fn test_server_side_piggyback_session_state_is_skipped() {
        // SESS_RET with one key/value, then End of Response (jnana patch).
        let data = [
            4, // opcode SESS_RET
            0, // ub2
            0, // ub1
            1, 1, // ub2 element count = 1
            1, // ub1
            1, 3, 3, b'k', b'e', b'y', // key length, key bytes
            1, 1, 1, b'v', // value length, value bytes
            0, // ub2 flags
            1, 4, // ub4 session flags
            2, 0x01, 0x2c, // ub4 session id
            1, 5, // ub2 serial
            MessageType::EndOfResponse as u8,
        ];
        let mut buf = ReadBuffer::from_slice(&data);
        skip_server_side_piggyback(&mut buf).unwrap();
        assert_eq!(buf.remaining_slice(), &[MessageType::EndOfResponse as u8]);

        // No elements; LTXID; an opcode it does not know is an error, not a desync.
        let mut buf = ReadBuffer::from_slice(&[4, 0, 0, 0, 0, 0, 0, 29]);
        skip_server_side_piggyback(&mut buf).unwrap();
        assert_eq!(buf.remaining_slice(), &[29]);
        let mut buf = ReadBuffer::from_slice(&[7, 1, 2, 2, 0xAA, 0x07, 29]);
        skip_server_side_piggyback(&mut buf).unwrap();
        assert_eq!(buf.remaining_slice(), &[29]);
        let mut buf = ReadBuffer::from_slice(&[7, 0, 29]);
        skip_server_side_piggyback(&mut buf).unwrap();
        assert_eq!(buf.remaining_slice(), &[29]);
        assert!(skip_server_side_piggyback(&mut ReadBuffer::from_slice(&[42])).is_err());
    }
}
