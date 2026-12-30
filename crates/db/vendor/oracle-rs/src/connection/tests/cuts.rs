//! Every response parser against a response cut into packets at every byte
//! (jnana patch 51): the same result as uncut, and nothing left for the next
//! statement; or, where the server stops part-way, an error and a cut
//! connection. Never another result.
//!
//! Not here: what each message holds (`connection.rs`'s own tests).

use super::*;
use crate::batch::BatchBuilder;

const BLOB_LOCATOR: [u8; 40] = [7; 40];

fn columns() -> Vec<ColumnInfo> {
    let mut column = ColumnInfo::new("A", OracleType::Varchar);
    column.data_size = 100;
    vec![column]
}

fn lob(oracle_type: OracleType) -> LobLocator {
    LobLocator::new(Bytes::from(BLOB_LOCATOR.to_vec()), 6, 0, oracle_type, 0)
}

/// An error message (4) as a server before 20c sends it; `code` 0 is the
/// call's success.
fn status(code: u16, rows: u8, text: &str) -> Vec<u8> {
    let mut m = vec![MessageType::Error as u8];
    m.extend([0; 8 + 6 + 5 + 5 + 4]);
    match code {
        0 => m.push(0),
        _ => {
            m.push(2);
            m.extend(code.to_be_bytes());
        }
    }
    match rows {
        0 => m.push(0),
        _ => m.extend([1, rows]),
    }
    if code != 0 {
        m.push(text.len() as u8);
        m.extend_from_slice(text.as_bytes());
    }
    m
}

/// A LOB answer: what comes first, the locator and what follows it, success.
fn lob_answer(before: &[u8], after: &[u8]) -> Vec<u8> {
    [before, &[MessageType::Parameter as u8], &BLOB_LOCATOR, after, &status(0, 0, "")].concat()
}

/// A row of one text column, then the cursor's end (ORA-01403).
fn row() -> Vec<u8> {
    let header = [MessageType::RowHeader as u8, 0, 0, 0, 0, 0, 0, 0];
    let data = [MessageType::RowData as u8, 3, b'a', b'b', b'c'];
    [&header[..], &data[..], &status(1403, 1, "ORA-01403: no data found")].concat()
}

/// The operations, and the response each is answered with.
fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let ok = |messages: Vec<u8>| [&PIGGYBACK[..], &messages].concat();
    vec![
        ("dml", ok(status(0, 3, ""))),
        ("dml error", ok(status(942, 0, "ORA-00942: table or view does not exist"))),
        ("fetch", ok(row())),
        ("scroll", ok(row())),
        ("plsql", ok(status(0, 1, ""))),
        ("batch", ok(status(0, 1, ""))),
        ("blob", ok(lob_answer(&[MessageType::LobData as u8, 6, 4, 29, 9, 23, 4, 29], &[1, 6]))),
        ("length", ok(lob_answer(&[], &[1, 77]))),
        ("trim", ok(lob_answer(&[], &[1, 5]))),
        ("write", ok(lob_answer(&[], &[]))),
        ("exists", ok(lob_answer(&[], &[1]))),
        ("temp", ok(lob_answer(&[], &[2, 0x03, 0x69, 0, 1, 10]))),
        // The server broke the call: its error follows the reset.
        ("broken", ok(status(1013, 0, "ORA-01013: user requested cancel"))),
    ]
}

async fn call(kind: &str, conn: &Connection) -> Result<String> {
    Ok(match kind {
        "dml" | "dml error" | "broken" => conn.execute("UPDATE t SET a = 1", &[]).await?.rows_affected.to_string(),
        "fetch" => format!("{:?}", conn.fetch_more(1, &columns(), 100).await?.rows),
        "scroll" => {
            let mut cursor = ScrollableCursor::new(5, columns());
            format!("{:?}", conn.scroll(&mut cursor, FetchOrientation::Next, 0).await?.rows)
        }
        "plsql" => conn.execute_plsql("BEGIN NULL; END;", &[]).await?.rows_affected.to_string(),
        "batch" => {
            let batch = BatchBuilder::new("INSERT INTO t VALUES (:1)").add_row(vec![Value::Integer(1)]).build();
            conn.execute_batch(&batch).await?.total_rows_affected.to_string()
        }
        "blob" => format!("{:?}", conn.read_blob(&lob(OracleType::Blob)).await?),
        "length" => conn.lob_length(&lob(OracleType::Blob)).await?.to_string(),
        "trim" => {
            conn.lob_trim(&lob(OracleType::Blob), 5).await?;
            "trimmed".to_string()
        }
        "write" => {
            conn.write_blob(&lob(OracleType::Blob), 1, b"x").await?;
            "written".to_string()
        }
        "exists" => conn.bfile_exists(&lob(OracleType::Bfile)).await?.to_string(),
        "temp" => format!("{:?}", conn.create_temp_lob(OracleType::Clob).await?.locator_bytes()),
        _ => unreachable!("{kind}"),
    })
}

/// The messages in DATA packets cut at `cuts`; `flagged`: the response ends
/// with the message 29 and the last packet says so.
fn packets(messages: &[u8], cuts: &[usize], flagged: bool) -> Vec<Vec<u8>> {
    let mut all = messages.to_vec();
    if flagged {
        all.push(MessageType::EndOfResponse as u8);
    }
    let mut from = 0;
    let mut out = Vec::new();
    for &to in cuts.iter().chain([all.len()].iter()) {
        out.push(answer(&all[from..to]));
        from = to;
    }
    if flagged {
        out.last_mut().unwrap()[PACKET_HEADER_SIZE] = 0x20;
    }
    out
}

/// The next request, if the client sends one.
async fn request(server: &mut TcpStream) -> bool {
    let mut header = [0u8; PACKET_HEADER_SIZE];
    if server.read_exact(&mut header).await.is_err() {
        return false;
    }
    let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let mut rest = vec![0u8; len - PACKET_HEADER_SIZE];
    server.read_exact(&mut rest).await.is_ok()
}

/// Runs `kind` against `sent`; `whole`: the server answers the next
/// statement too, else it hangs up after `sent`. The result, and whether the
/// connection is still good for another statement.
async fn run(kind: &'static str, sent: Vec<Vec<u8>>, flagged: bool, whole: bool) -> (std::result::Result<String, String>, bool) {
    let (conn, mut server) = stand_in().await;
    conn.inner.lock().await.capabilities.supports_end_of_response = flagged;
    let served = tokio::spawn(async move {
        request(&mut server).await;
        if kind == "broken" {
            server.write_all(&marker(1)).await.unwrap();
            request(&mut server).await; // the client's RESET
            server.write_all(&marker(2)).await.unwrap();
        }
        for packet in sent {
            // The client may have gone: it cut the connection.
            if server.write_all(&packet).await.is_err() {
                return;
            }
            tokio::task::yield_now().await;
        }
        if whole && request(&mut server).await {
            for packet in packets(&status(0, 0, ""), &[], flagged) {
                let _ = server.write_all(&packet).await;
            }
            let _ = request(&mut server).await;
        }
    });
    let limit = std::time::Duration::from_secs(10);
    let result = tokio::time::timeout(limit, call(kind, &conn)).await.expect("the call never returned");
    let good = !conn.is_closed()
        && tokio::time::timeout(limit, conn.execute("UPDATE t SET a = 2", &[])).await.expect("the next call never returned").is_ok();
    served.abort();
    (result.map_err(|e| e.to_string()), good)
}

async fn every_cut(flagged: bool) {
    for (kind, messages) in cases() {
        let whole = run(kind, packets(&messages, &[], flagged), flagged, true).await;
        assert!(whole.1, "{kind}: uncut, the connection goes on: {:?}", whole.0);
        match kind {
            "dml error" => assert!(whole.0.as_ref().is_err_and(|e| e.contains("ORA-00942")), "{kind}: {:?}", whole.0),
            "broken" => assert!(whole.0.as_ref().is_err_and(|e| e.contains("ORA-01013")), "{kind}: {:?}", whole.0),
            _ => assert!(whole.0.is_ok(), "{kind}: {:?}", whole.0),
        }
        let len = messages.len() + usize::from(flagged);
        let every_byte: Vec<usize> = (1..len).collect();
        // A flagged response's last packet is never empty: the flag ends it.
        let ends = if flagged { len } else { len + 1 };
        for cut in (0..ends).map(|at| vec![at]).chain([every_byte]) {
            let cut_run = run(kind, packets(&messages, &cut, flagged), flagged, true).await;
            assert_eq!(cut_run, whole, "{kind} cut at {cut:?}, flagged: {flagged}");
        }
        // The server stops part-way.
        for at in 0..messages.len() {
            let mut sent = packets(&messages, &[at], flagged);
            sent.truncate(1);
            sent[0][PACKET_HEADER_SIZE] = 0;
            let (result, good) = run(kind, sent, flagged, false).await;
            assert!(result.is_err() && !good, "{kind} stopped at {at}, flagged: {flagged}: {result:?}");
        }
    }
}

#[tokio::test]
async fn test_a_response_cut_anywhere_reads_the_same() {
    every_cut(false).await;
}

#[tokio::test]
async fn test_a_flagged_response_cut_anywhere_reads_the_same() {
    every_cut(true).await;
}

#[tokio::test]
async fn test_flush_out_binds_is_answered_and_the_rest_is_read() {
    for flagged in [false, true] {
        let (conn, mut server) = stand_in().await;
        conn.inner.lock().await.capabilities.supports_end_of_response = flagged;
        let served = tokio::spawn(async move {
            request(&mut server).await;
            for packet in packets(&[MessageType::FlushOutBinds as u8], &[], flagged) {
                server.write_all(&packet).await.unwrap();
            }
            let mut sent = [0u8; PACKET_HEADER_SIZE + 3];
            server.read_exact(&mut sent).await.unwrap();
            assert_eq!(sent[PACKET_HEADER_SIZE + 2], MessageType::FlushOutBinds as u8);
            for packet in packets(&status(0, 2, ""), &[], flagged) {
                server.write_all(&packet).await.unwrap();
            }
            server
        });
        assert_eq!(conn.execute("UPDATE t SET a = 1", &[]).await.unwrap().rows_affected, 2, "flagged: {flagged}");
        assert!(!conn.is_closed());
        served.await.unwrap();
    }
}
