# Jnana patches to oracle-rs 0.1.7

Vendored from crates.io `oracle-rs 0.1.7` (latest at the time). Every change is
marked `jnana patch` in `src/connection.rs`. All were found against Oracle Free
23ai (protocol 319, large SDU) and are candidates for upstream.

1. **MARKER packets under large SDU** (`ConnectionInner::send_marker`,
   `Connection::send_marker`). With protocol >= 315 the TNS packet length is a
   4-byte field, but markers were written with a 2-byte length plus 2 zero bytes,
   so the server read a bogus length and dropped the connection. Every server
   error (ORA-00942, ORA-01476, ...) therefore closed the session
   ("Oracle closed the connection without providing error details").
2. **Error info on 20c+ servers** (`parse_error_info`, `parse_error_response`).
   The two UB4 fields added in 20c (sql type, server checksum) were not skipped,
   so the message text was read from the wrong offset (`"ORA-00942: \u{3}"`).
   `parse_error_info_with_rowcount` already skipped them; now all three agree.
   (`parse_error_message_info` is now unused; see 4.)
3. **Multi-packet responses** (`execute_query_with_params` initial and LOB
   define responses, `fetch_more`). These parsed a single TNS packet; a batch
   larger than one packet left the rest in the socket and desynchronised the
   next call ("early eof"). The server neither flags the last packet nor fills
   packets to the SDU, so the parsers now report `BufferUnderflow` when the data
   ends before the terminal message, and the callers append the next packet
   (`append_next_packet`) and parse again.
4. **"More rows" detection** (`parse_query_response_with_columns`,
   `parse_fetch_response`). `has_more_rows` was hard-coded to false after the
   prefetch, and fetch used `parse_error_message_info`, which misread the rowid
   and 20c fields and treated the cumulative row count as "more rows". Both now
   use `parse_error_info_with_rowcount` and, like python-oracledb, report more
   rows unless the server returned ORA-01403. (`parse_error_message_info` is
   left in place, unused.) Note `fetch_more` returns `cursor_id: 0`; callers
   keep the id from the execute.
5. **Fetch request packet** (`messages/fetch.rs`, new `build_request_with`).
   It wrote a 2-byte length under large SDU, excluded the data flags from the
   length, sent sequence number 0 and omitted the token number required with
   TTC field version >= 18 (23ai); the server dropped the connection on every
   `fetch_more`.
6. **`BreakHandle` (experimental, unused)** (`Connection::break_handle`,
   `BreakHandle::send_break`, new `socket2` dependency). After the handshake a
   duplicate of the plain-TCP socket is kept, so an in-band INTERRUPT marker
   can be sent without the connection lock (like python-oracledb's
   `_break_external` without OOB). Against Oracle Free 23ai (the server reports
   no OOB support in ACCEPT) the server ignored the marker during
   `DBMS_SESSION.SLEEP`. With an urgent `!` byte (MSG_OOB) added the sleep still
   completed, and the session then hung on its next call. Jnana therefore cancels
   Oracle calls only with `ALTER SYSTEM CANCEL SQL` (needs ALTER SYSTEM and
   SELECT on v$session; without them `cancel()` returns a clear error). A real
   fix needs OOB negotiation plus the break/reset handshake on the reading side.
   Phase 4 batch B: used only behind Jnana's `control::ORACLE_BREAK_VERIFIED`
   (false). The reset handshake on the reading side (`handle_marker_protocol`:
   BREAK received → send RESET → read to the server's RESET → the ORA-01013
   data packet is the call's error) is what a break relies on; whether the
   server answers the in-band INTERRUPT with a BREAK is what the live test
   `oracle_break_interrupts_sleep_and_session_stays_usable` checks in QA.
   While the flag is false that test returns before it connects (a skip, not
   a pass): QA sets the flag to true in a test build and runs it against a
   live Oracle. A pass is evidence for that server version and configuration
   only; turning the flag on for everyone needs passes on each Oracle version
   and setup (TLS off, plain TCP) the flag is meant to cover.
   `BreakHandle::shutdown` shuts the duplicated socket down both ways; Jnana
   uses it when a session's logoff cannot get the connection within 2 s (a
   call still holds it), so the transport never outlives close.
7. **Row-header bit vector** (`parse_row_header`, query path). The bit vector in
   a RowHeader message marks which columns of the next row repeat the previous
   row's value; it was skipped on the query path (the fetch path applied it).
   It is now applied to the next row, as in python-oracledb.
8. **Columns without a buffer** (`parse_row_data_with_bitvector`). A column
   with size 0 in the describe info (e.g. a bare `NULL` literal) sends no
   data, but a value was read for it anyway, swallowing the next row's bytes:
   `SELECT 'A', NULL FROM dual UNION ALL SELECT 'B', NULL FROM dual` returned
   one row with garbage, and catalog queries lost rows (views missing from the
   object list). Such columns are now NULL without reading, except LOBs, LONG,
   LONG RAW, UROWID, cursors, objects, JSON and vectors (python-oracledb's
   `_process_column_data` rule). `ColumnInfo::buffer_size` is never filled in by
   the describe parser, so the check uses `data_size`.

Patches 9 to 11 were found against Oracle Database 19c Enterprise Edition
(19.19, protocol 318, TTC field version 12), where no connection worked.

9. **No out-of-band (OOB) support advertised** (`ConnectMessage::from_config`,
   `perform_handshake`). CONNECT offered OOB, and when the server accepted it
   (19c on Linux does; Oracle Free 23ai does not) `send_oob_check` wrote the
   `!` byte in-band instead of as TCP urgent data. The server took it for the
   start of a packet and the handshake hung. The client no longer offers OOB,
   as python-oracledb's asyncio mode, so the check is never requested.
10. **20c error-info fields only on 20c+ servers** (`skip_20c_error_fields`,
    used by `parse_error_info`, `parse_error_response`,
    `parse_error_info_with_rowcount`; new `Connection::ttc_field_version`).
    Patch 2 skipped the sql type and server checksum unconditionally. Servers
    with TTC field version < 20.1 (14) do not send them, so every response was
    read 2 bytes too far: `BufferUnderflow`, which patch 3 treats as "more
    packets follow", so the call then waited forever. The skip now depends on
    the agreed field version, as in python-oracledb's `_process_error_info`.
11. **Listener refusals keep their reason** (`send_connect_packet`). A REFUSE
    packet was reported as "Connection refused by server" without the code. It
    is now parsed with `RefuseMessage`, giving `InvalidServiceName`
    (ERR=12514), `InvalidSid` (ERR=12505) or `ConnectionRefused` with the code.
12. **Connect timeout applied** (`Connection::connect_with_config`, new
    `connect_unbounded`). `Config::connect_timeout` (default 10 s) was only
    used by the unused `transport::tcp` helper, so a server that accepted the
    socket and then went quiet (seen with a 19c container starved of memory:
    the listener froze for 30 to 70 s) made the connect wait forever. The
    whole connect (TCP, TLS, handshake, authentication) now runs under the
    limit and fails with `ConnectionTimeout`; a zero duration disables it.
    Jnana sets 30 s per session.
13. **Cursors are closed** (`ConnectionInner::queue_cursor_close`,
    `with_close_cursors_piggyback`, `send`; `Connection::release_cursor`,
    `release_finished_cursor`, `last_cursor_id`). The driver never closed a
    server cursor (`close_cursor` only marks a struct), so every statement,
    failed ones included, left one open and a session ended in ORA-01000
    after `open_cursors` statements (300 by default). Finished cursors are
    now queued and sent as a close-cursors piggyback (function 105) ahead of
    the next single-packet function message, as python-oracledb does; the
    piggyback takes that request's sequence number and the request gets the
    next. Queued by the driver: DML, DDL and PL/SQL after the execute, a
    query once its rows are exhausted (execute or `fetch_more`), a failed
    fetch, and a failed statement (its cursor id comes from the error info).
    The caller calls `release_cursor` only for a result it abandons with rows
    left. All of this is off while the statement cache is on, since cached
    statements re-execute their cursors by id.
14. **LONG / LONG RAW columns** (`parse_query_response_with_columns`,
    `parse_row_data_with_bitvector`). The server sends no prefetch rows with
    the execute when such a column is selected: no rows, error 0, a cursor
    id. That was taken for an empty result (`has_more_rows` required rows),
    so any query with a LONG column returned nothing. It now reports more
    rows unless the server said ORA-01403, and the caller's first fetch
    brings them. In fetched rows each LONG value is followed by a null
    indicator (SB4) and a return code (UB4), now skipped as in
    python-oracledb's `_process_column_data`.
15. **Proxy authentication** (`AuthMessage::split_proxy_user`,
    `with_proxy_user`, `build_phase_two`; `Connection::authenticate`). A user
    written as `proxy[target]`, the syntax of SQL*Plus and python-oracledb,
    was sent to the server as one name. It now logs in as `proxy` and sends
    `PROXY_CLIENT_NAME=target` with the second auth message, giving a session
    as `target`. Without it a proxy account could only log in as itself,
    which typically owns and sees nothing (an empty object list).
16. **Repeated values across fetch batches** (`parse_fetch_response`,
    `fetch_more`, `execute_query_with_params`; new
    `ConnectionInner::last_rows`). The server sends a column that equals the
    previous row's value as "duplicate" (bit vector) also for the first row
    of a fetch batch, meaning the last row of the batch before. Each batch
    started with no previous row, so those values became NULL, and the NULL
    was then copied down the rest of the batch: in Jnana's object list every
    owner after the first 100 rows came back empty (a blank schema group).
    The last row per cursor is now kept and seeds its next fetch; it is
    dropped when the cursor is closed.
17. **SYSDBA sign-in** (`Config::sysdba`, `Connection::authenticate`).
    `AuthMessage::with_sysdba` existed but nothing set it; the config flag
    now does.
18. **TLS verification modes and provider** (`TlsConfig::custom_verifier`,
    `build_client_config`, `src/transport/tls.rs`). `verify_server` was never
    read, so TLS always verified the full chain and host name; Jnana passes
    its own verifier (none / CA only / full). The config is built with an
    explicit crypto provider (the process default, else ring): with both
    ring and aws-lc-rs features unified into rustls, `ClientConfig::builder()`
    found no default and panicked.
19. **Requests longer than the SDU** (`ConnectionInner::send`). A request was
    always written as one DATA packet, however long. Past the negotiated SDU
    (8 KB on the 19c tested) the server closed the connection: any statement
    longer than about 8 KB failed with "Broken pipe" / "Connection reset by
    peer", and Jnana reconnected without running it. A DATA packet longer
    than the SDU now goes out through `send_multi_packet`, split into
    SDU-sized packets that keep the data flags (after the close-cursors
    piggyback, which is only added when it fits in one packet).
20. **Charset form of query columns** (`parse_describe_info`). The column
    describe of the query path read the charset form and dropped it, so
    every column had `csfrm` 0: CLOB and NCLOB could not be told apart, and
    the LOB defines sent 0 for character columns. It is now kept.
21. **CLOBs fetched inline** (`Config::clobs_as_long`, `ColumnInfo::fetch_as_long`
    and `fetch_type`, `execute_query_with_params`, `write_column_defines`,
    `parse_row_data_with_bitvector`, `parse_column_value`). A CLOB came
    back as a locator, and reading it cost a round trip per value: a
    `SELECT *` of 100 rows with six CLOB columns took 20 s against a remote
    19c, the rows arriving one at a time. With the flag on, the LOB define
    step defines CLOB (csfrm 1) columns as LONG, like python-oracledb's
    `fetch_lobs=False`, so the text comes with the rows (patch 14 handles
    the LONG row format). `oracle_type` stays `Clob`; the parser goes by
    `fetch_type()`. NCLOB, BLOB and BFILE stay locators. An empty CLOB then
    reads as NULL, as an empty LONG does.
22. **TCP keep-alive** (`Config::tcp_keepalive`, `connect_unbounded`). The
    socket had no keep-alive, and a firewall/VPN on the way to a remote 19c
    silently dropped sessions idle for ~10 minutes; the next call then hung
    until the OS gave up (~40 s, "Operation timed out"). With the option
    set (Jnana: 60 s) probes start after that much idle time, every 15 s,
    like python-oracledb's `expire_time`. They also cover a session that
    waits on a long-running statement.
23. **Server-side piggybacks** (`skip_server_side_piggyback`, in the batch,
    fetch, query, PL/SQL and DML response parsers). The server pushes
    message type 23 when session state changes, e.g. after
    `ALTER SESSION SET CURRENT_SCHEMA` on 23ai (opcode SESS_RET). It was not
    parsed: its bytes were read as message types, the response desynced and
    the call failed with "buffer underflow: need 70 bytes but only 32
    available". Same layout as python-oracledb's
    `_process_server_side_piggyback`; an unknown opcode is an error, not a
    silent desync.
    LTXID (opcode 7, Transaction Guard): after its UB4 length the LTXID is
    itself a length-prefixed (possibly chunked) byte sequence. Skipping the
    UB4 length as raw bytes left part of it in the stream (the inner length
    was taken for payload), so the next message was misread and the call
    could wait for a packet that never comes. It is now skipped with
    `skip_raw_bytes_chunked`, as python-oracledb does.
24. **A broken-off call never succeeds** (`execute_dml_with_params`,
    `parse_dml_response`). Cancelling a PL/SQL call with `ALTER SYSTEM
    CANCEL SQL` (live QA on 23ai: `BEGIN DBMS_SESSION.SLEEP(6); END;`)
    came back as success with 0 rows affected. Only a BREAK marker started
    the reset handshake; any other marker fell through and was parsed as an
    empty DML response, which counted as success. Now every marker during
    a call runs the handshake (a RESET already received goes straight to the
    error packet); a marker still unanswered by a DATA packet is an error;
    and a DML response without the call's status (Error 4 or Status 9
    message) is an error rather than "0 rows affected".
25. **PL/SQL OUT binds** (`parse_out_bind_row`, `parse_plsql_response`,
    `execute_plsql`). Each OUT value is followed by its actual length (sb4),
    which python-oracledb reads (`_process_column_data`, `if not
    self.in_fetch`) and the driver did not: with more than one OUT bind
    every value after the first was misread. Found as DBMS_OUTPUT lines
    missing in the terminal (live QA, 23ai): the line count came back NULL.
    A negative length on a BOOLEAN is NULL; another non-zero length is a
    truncation error. A response larger than one packet is read on: after
    a full packet, a parse that runs out of data (or ends before an Error,
    Status or unknown message) reads the next packet and parses again.
26. **The reset handshake always sends RESET** (`execute_dml_with_params`,
    `handle_marker_reset`). Patch 24 skipped sending the client's RESET when
    the server's marker was already a RESET (what `ALTER SYSTEM CANCEL SQL`
    produces on 23ai: before patch 24 that marker fell through as "0 rows
    affected"), then waited for the error packet, which the server only
    sends after the client's RESET: a cancelled call hung (live QA). As in
    python-oracledb's `_reset`, the RESET is always sent; when the marker
    that started it is itself a RESET, it counts as the server's (no wait
    for another), and every further marker is skipped until the DATA packet.
    `handle_marker_reset` takes the triggering packet for that check.
27. **Compilation warnings** (`parse_error_info`,
    `parse_error_info_with_rowcount`, `Connection::take_compile_warning`).
    A `CREATE PROCEDURE …` that compiles with errors succeeds with a warning:
    the error-info message's second flags byte has 0x20 set, which
    python-oracledb reports as "creation succeeded with compilation errors".
    The byte was skipped, so the terminal printed "Procedure created.".
    It is now kept, and Jnana's driver reads it after each call; SQL*Plus
    prints "Warning: Procedure created with compilation errors.".
28. **TIMESTAMP WITH TIME ZONE wall time** (`types/date.rs`:
    `decode_oracle_timestamp`, `encode_oracle_timestamp`, new
    `shift_minutes`). The wire value is UTC with the zone's offset beside
    it; the decoder kept the UTC fields and only attached the offset, so
    `18:31:49 +05:30` read as `13:01:49 +05:30` (live QA). As in
    python-oracledb, the offset is now added to the date and time
    (calendar-aware), and the encoder subtracts it.
29. **A cancel between or during fetches** (`fetch_more`, new
    `append_next_packet_or_marker`). `ALTER SYSTEM CANCEL SQL` while a
    result was streaming answered the next fetch with a MARKER; the fetch
    parsed it as an empty last batch ("600 rows", no error) and left the
    server's reset and error packet unread, so the next call hung (module
    sweep, `live_cancel_mid_stream`). The fetch now runs the reset
    handshake on a MARKER (first packet or a continuation), closes the
    cursor and returns the error (ORA-01013).
30. **A cut exchange ends the connection** (`Call`, `Connection::call`,
    `ConnectionInner::cut` and `unanswered`; used by every call that sends
    a request). Nothing in a response says which request it answers. A call
    dropped while its answer was still to come (or ended by an error
    part-way through it) left that answer in the socket, and every later
    call read the one before its own: a SELECT after a dropped UPDATE and
    its ROLLBACK came back as "0 rows affected". A call that ends without
    rows or the server's own error now closes the connection (the socket
    shut down, `is_closed()` true), and the server rolls its transaction
    back. No round trip is added.
31. **BINARY_FLOAT / BINARY_DOUBLE in rows** (`parse_column_value`,
    `types/binary.rs`: new `binary_float_text`, `binary_double_text`). Both
    types fell to the default arm and their IEEE wire bytes were read as
    UTF-8 (0.1 showed as eight replacement characters). They are now decoded
    and given as text, like NUMBER: the shortest that reads back to the
    same value, `Inf`, `-Inf` and `NaN` by name.
32. **SQL NULL in a JSON column** (`parse_lob_value`). It came back as the
    JSON value `null`; it is now `Value::Null`. An OSON value that cannot be
    decoded reads `<undecodable JSON>`, not `null`.
33. **Empty CLOB fetched inline** (withdrawn). Reading "indicator 0, return
    code 0" after a LONG value as an empty CLOB did not hold live (23ai): an
    empty CLOB fetched as LONG arrives as NULL does. python-oracledb's thin
    mode reads None there too (`base.pyx` `_process_column_data`, `buffer.pyx`
    `read_oracle_data`), so the two are not told apart in an inline CLOB.
34. **Implicit results of a block or CALL** (`parse_dml_response`, new
    `Connection::take_implicit_results`). `DBMS_SQL.RETURN_RESULT` answers
    an execute with message 27, which the DML parser did not know and read
    byte by byte as other messages. It is now parsed and the result sets
    kept (`Connection::take_implicit_results`); Jnana fetches each with
    `fetch_implicit_result_with_size`, which now reads a batch over several
    packets and seeds the next fetch's duplicate columns, as `fetch_more`
    does.
35. **INTERVAL and BOOLEAN** (`parse_column_value`, new `types/interval.rs`).
    Both fell to the default arm and were read as UTF-8 bytes. Intervals are
    now the text Oracle reads back (`+01-02`, `+01 02:03:04.500000`), BOOLEAN
    is `true` / `false`.
36. **ROWID and UROWID** (`parse_rowid_value`, `parse_urowid_value`,
    `ColumnInfo::defined_as_text`). Natively fetched, their parts were read
    as text bytes. They are decoded as python-oracledb does; in a query
    re-executed with LOB defines they are asked for as VARCHAR2 and read by
    what the server describes then (patch 40).
37. **NCHAR and NVARCHAR2** (`parse_column_value`). Values of charset form 2
    travel in UTF-16BE when the national character set is AL16UTF16 and were
    read as UTF-8.
38. **Nothing undecoded passes for a value** (`OracleType::Unknown`,
    `undecodable`). An unknown type number was taken for VARCHAR2 and its
    bytes shown; a type without a decoder, a TIMESTAMP WITH TIME ZONE with a
    region name (which failed the call) and a VECTOR that can't be decoded
    (which read NULL) now read `<undecodable …>`.
39. **Object columns** (`parse_describe_info`, `parse_object_value`). The
    type's OID, and in rows the type OID and OID, are a UB4 length followed
    by length-prefixed bytes; reading them without the second length byte
    lost the place in the stream. The type's schema and name are now kept.
40. **Rows after a define, returned cursors and NCLOB.** Checked against
    python-oracledb 26.2.0 `thin/messages/base.pyx`, `execute.pyx`,
    `thin/lob.pyx` and `thin/packet.pyx`.
    - A define that changes a column's type (ROWID to VARCHAR2) is answered
      with a new describe, which names a CLOB a CLOB although its rows carry
      the LONG it was defined as. It replaced the defined columns, the text
      was read as a locator and the call never ended. `redescribed` keeps
      the define (`_adjust_metadata`); a ROWID's rows are read as text only
      when the server says VARCHAR2.
    - A returned cursor is fetched with an execute, whose answer has return
      parameters (8) before the status. The fetch parser stopped at them as
      "no more rows", losing the rest. It now reads them, seeds duplicate
      columns from the batch before, runs the reset on a MARKER and closes a
      finished cursor. Callers ask for every batch with
      `fetch_cursor_with_size` (`cursor.pyx` `fetch_rows`).
    - Both row parsers read warnings and tokens, and fail on a message they
      don't know instead of returning the rows before it as all of them.
    - Return parameters: a key/value pair's values follow their lengths only
      when those aren't 0.
    - `ColumnInfo::buffer_size` is filled by the describe (it was 0 in every
      define); defines size text at 4 bytes a character and LONG unbounded.
    - A NULL UROWID (length 0) no longer reads a second value.
    - NCLOB data is UTF-16BE whatever the locator's flags say
      (`LobLocator::decode_text`, `_get_encoding`).
41. **Nanoseconds** (`types/date.rs`, `OracleTimestamp::nanos_past_micro`).
    A TIMESTAMP(7) to (9) was cut to microseconds on reading, so a key or an
    export wrote another value. The nanoseconds past the microsecond are now
    kept, encoded again, and shown by `Value`'s `Display` when not zero.
42. **A large LOB read in pieces** (`connection.rs`,
    `Connection::read_lob_pieces`). A response of many packets is parsed again
    for each one (patch 3), so one read of a LOB of many megabytes did not end.
    The pieces' bytes are joined and decoded once, so a surrogate pair that two
    pieces share is whole.
43. **Bound values over 252 bytes** (`messages/execute.rs`). A String or RAW
    value over 252 bytes was written as one chunk with no closing chunk of
    none: an UPDATE was refused (ORA-01461, ORA-01483) and an INSERT waited
    without an end. It now goes through `write_bytes_with_length`, and a value
    announced over the server's longest string (4000 bytes, or 32767) is
    written after the row's other values, as python-oracledb writes LONG
    binds. Present since the crate was vendored.
44. **Small NUMBERs** (`types/number.rs`, `encode_oracle_number`). The test
    for an odd power of ten missed negative ones, so a bound 0.05 was stored
    as 0.5 (and 0.0001 as 0.001): every value below 0.1 with an odd count of
    zeros after its point, ten times too large. Present since vendoring.
45. **A zone by region** (`connection.rs`, `REGION_MARK`). A TIMESTAMP WITH
    TIME ZONE with a region now carries its id and its moment in UTC, for the
    caller to name; an undecodable value's words carry Jnana's stand-in mark.
46. **Out-of-band breaks** (`Config::oob`, `ConnectMessage`,
    `Connection::connect_with_config`, `BreakHandle`,
    `ConnectionInner::drop_late_break`), after python-oracledb 26.2.0
    (`connection.pyx`, `thin/protocol.pyx`). Asked for by the caller and only on
    plain TCP, CONNECT offers attention; where ACCEPT takes it and asks for the
    check, one urgent byte and a RESET marker go. Nothing answers the check, so
    the protocol negotiation after it must come within 5 s: else the
    connection is made again without. Patch 9's hang was the `!` written as
    ordinary data; it goes with `MSG_OOB` now. A break is the urgent byte
    (where taken) and the in-band INTERRUPT marker, so it still arrives where
    urgent data is dropped on the way. A break the server handles only after
    the call's answer is read and thrown away before the next request (5 s,
    or 200 ms when the call already met the server's marker), so the next
    statement never gets its ORA-01013. A server that sends no error after
    its reset keeps the connection. A break that landed between two fetches
    still stops the statement: its next `fetch_more` answers ORA-01013
    without asking the server. Not verified against a server: Jnana turns it
    on only with `JNANA_ORACLE_BREAK=1`.

47. **The sign-in's own error** (`connection.rs`, `auth_error`,
    `auth_rejection`; `messages/auth.rs`). A MARKER in the second logon phase
    was reported as a wrong password whatever the server's reason: an expired
    password (28001), a locked account (28000) and a full session limit (2391,
    18, 20) all read as ORA-01017. As python-oracledb, the driver now does the
    RESET and reads the error packet; an error message in either phase's
    answer is read the same way, and a warning before the parameters (28002,
    28011) is skipped. A server that answers 01017 on purpose still does.
    Not yet verified against a server.

48. **REDIRECT** (`connection.rs`, `send_connect_packet`,
    `connect_unbounded`, `redirect_addresses`; `config.rs`,
    `follow_redirects`). A listener that sends the connection on (every
    RAC/SCAN address, shared servers, some connection managers) failed with
    "redirect not implemented". As python-oracledb's `_connect_phase_one`:
    the address and connect data are read from the packet or the next, the
    socket is closed, and the new address (each of an ADDRESS_LIST in turn) is
    connected to with that connect data and the packet's redirect flag, TLS as
    before; at most four hops, never the same one twice. With
    `follow_redirects` off the connect fails naming the address.
49. **A way to what a redirect names** (`config.rs` `Via`, `redirect_via`;
    `connection.rs` `reach`). Behind an SSH tunnel the addresses a listener
    names can only be reached by the tunnel's last hop. The caller gives the
    address to connect to in their place, one for each connection, or says
    why there is none; TLS and the connect data are unchanged.
50. **What stands between a response's messages** (`connection.rs`,
    `read_aside` and every response parser; `messages/auth.rs`; `error.rs`).
    A shared server puts a server-side piggyback (23) before most answers,
    errors included: an ordinary ORA-00942 read as "Expected error message
    type 4, got 23" and the connection was given up. One reader now takes the
    piggyback, status (9), warning (15), flush-out-binds (19), end of response
    (29) and token (33) wherever a response is read. Any other type is
    `Error::UnknownMessage` in every parser (batch, DML, PL/SQL and LOB ones
    skipped it byte by byte or stopped without a word). Not yet verified
    against a server.
51. **A response is read whole, or the connection is cut**
    (`connection/answer.rs`, every response parser, `buffer/read.rs`). A LOB
    read whose packet ended inside the closing error message stopped at the
    first byte 4, swallowed the failed parse and said success; the rest stayed
    in the stream, and later statements showed other statements' values. Now
    one reader (`read_answer`) reads until the parser has met what closes the
    response (the error message 4 or a status; only the error message in a
    query or fetch), reading on where the data runs short; on a server that
    flags the end of its responses, to the flag or the message 29. A 29 before
    anything closed the response is an error. Only rows and the server's own
    error keep the connection; anything else, an unknown message included,
    cuts it. Flush-out-binds (19) is answered with a 19; server piggyback
    opcode 10 (session signature) is read; `skip_ub2`/`ub4`/`ub8` refuse
    lengths the type doesn't have; array DML row counts are read whenever
    asked for. `connection/tests/cuts.rs` cuts canned responses at every byte.
52. **A second TLS handshake where the listener asks** (`connection.rs`,
    `renegotiate_tls_if_asked`; `transport/tls.rs`, `into_tcp`). Over TCPS
    the RESEND (or ACCEPT) after the listener hands the connection over has the
    packet flag 0x08: the server drops the TLS session and waits for a new
    handshake on the same socket. It was ignored, so no TCPS connect got
    through ("cannot decrypt peer's message"). As python-oracledb's
    `renegotiate_tls`: the socket is taken back and a handshake made again with
    the same configuration and checks, then the connect request is resent.
53. **Blocks' cursors are closed, and an ORA- answer to a ping is alive**
    (`connection.rs`, `release_statement_cursor`, `ping`,
    `session_is_over`). `execute_plsql` and `execute_batch` never closed their
    cursor, so about 298 DBMS_OUTPUT reads later the session failed with
    ORA-01000; the ping that follows a failed statement is a query, failed the
    same way, and the connection was given up with its transaction.
54. **A fetch not sent after a break is `Error::Stopped`** (`connection.rs`
    `fetch_more`; `error.rs`). It was a made-up `ORA-01013`, told as the
    server's answer.
55. **No ORA code the server didn't send** (`connection.rs` `unbound_check`,
    `auth_rejection`; `messages/auth.rs`; `error.rs`). A bind with no value
    is `Error::UnboundBind` (was a made-up `ORA-01008`); a sign-in refused
    with no error behind it is `Error::SignInRefused` (was an
    `AuthenticationFailed` that Jnana told as `ORA-01017`).
56. **One break a call, and a second BREAK answered** (`connection.rs`
    `BreakHandle::send_break`, `drop_late_break`, `answer_second_break`).
    Sending the urgent byte and the INTERRUPT marker together had the server
    break twice; a BREAK after our RESET was skipped, and both sides waited
    (a stopped DDL behind a dispatcher). Now the urgent byte goes alone where
    the server takes it, the marker follows after 1 s only if the call is
    still under way (urgent data is lost through SSH) or, as python-oracledb
    does, before the leftover of a break is read; a second BREAK gets a second
    RESET. The timer is armed only for a call in flight, sends nothing once
    the break was met, and its marker is not sent twice; a second RESET only
    where a break went out, so an ordinary error reads as before.
57. **A further RESET followed by silence is answered** (`connection.rs`
    `answer_further_reset`, `FURTHER_RESET_AFTER`, `ConnectionInner::early`).
    `ALTER SYSTEM CANCEL SQL` crossing an error makes the server break the
    call twice and withhold the error until it has a RESET for each; skipping
    the second left both sides waiting (30 hung sessions in 9,459 rounds, none
    in 23,910 with this). Answered only after 300 ms with no byte: in the
    harmless order the error follows within 40 ms and nothing may be sent.
    Plain and TLS alike: one `read`, which loses nothing when given up, and
    its byte is handed to the next packet. Not asked of where a break went
    out, since `CANCEL SQL` sends none. At a dispatcher the server's INTERRUPT
    marker (3) stays unanswered: the RESET after it is, once.
58. **A connection that closed is not alive** (`connection.rs` `ping`,
    `send_simple_function_inner`). A ping whose call was broken off and then
    closed came back as the driver's own error of code 0, which read as the
    server's answer. On the simple-function path a first marker that isn't a
    BREAK, or a close during the reset, counts as done for a logoff only.
