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
   (`parse_error_message_info`, used by scrollable cursors, is still unpatched.)
3. **Multi-packet responses** (`execute_query_with_params` initial and define
   receives, `execute_dml_with_params`, `fetch_more`). These read a single TNS
   packet; a prefetch batch larger than one SDU left the rest in the socket,
   desynchronising the next call ("early eof"). They now use the existing
   `receive_response`, which accumulates packets until END_OF_RESPONSE.
