//! One response read whole: its packets, until what is in them is proven to
//! be all of it (jnana patch 51).
//!
//! Not here: what the messages say (the parsers in `connection.rs`).
//!
//! Nothing in a response says how long it is, and a packet may end anywhere,
//! inside a message too. So a parser answers only once it has read the
//! message that closes the response, and says `BufferUnderflow` while it
//! hasn't: the next packet is then read and the whole is read again. A server
//! that flags the end of its responses (23ai) is read to that flag, or to the
//! message 29, so that nothing is left for the next call. Any other error
//! leaves the exchange open, and the connection is cut ([`super::Call`]):
//! never kept on a guess.

use bytes::Bytes;

use super::{Connection, ConnectionInner};
use crate::buffer::WriteBuffer;
use crate::constants::{data_flags, MessageType, PacketType, PACKET_HEADER_SIZE};
use crate::error::{Error, Result};

/// What came for a request.
enum Read<T> {
    /// What the parser made of the whole response.
    Answer(Result<T>),
    /// The server broke the call: its MARKER, to be answered with a reset.
    Marker(Bytes),
}

fn is_marker(packet: &[u8]) -> bool {
    packet.get(4) == Some(&(PacketType::Marker as u8))
}

/// A DATA packet's payload: its flags, then messages.
fn payload_of(packet: &[u8]) -> Result<&[u8]> {
    match packet.get(PACKET_HEADER_SIZE..) {
        Some(payload) if payload.len() >= 2 && packet[4] == PacketType::Data as u8 => Ok(payload),
        _ => Err(Error::Protocol("an unexpected packet where a response was to come".to_string())),
    }
}

/// Whether the payload's flags say the response ends with it.
fn flagged_end(payload: &[u8]) -> bool {
    u16::from_be_bytes([payload[0], payload[1]]) & (data_flags::END_OF_RESPONSE | data_flags::EOF) != 0
}

impl Connection {
    /// The response that begins with `first`, as `parse` reads it (data
    /// flags, then messages). A call the server broke ends in its error.
    pub(super) async fn read_answer<T>(
        &self,
        inner: &mut ConnectionInner,
        first: Bytes,
        parse: impl FnMut(&[u8]) -> Result<T>,
    ) -> Result<T> {
        match inner.read_packets(first, parse).await? {
            Read::Answer(result) => result,
            Read::Marker(marker) => {
                let packet = inner.handle_marker_reset(&marker).await?;
                Err(self.read_error(inner, packet).await)
            }
        }
    }

    /// The error a broken call ends with, from its first packet after the
    /// reset. The server's own ([`Error::OracleError`]) is read whole.
    pub(super) async fn read_error(&self, inner: &mut ConnectionInner, first: Bytes) -> Error {
        match inner.read_packets(first, |payload| self.parse_error_response(payload)).await {
            Ok(Read::Answer(Err(error))) => error,
            Ok(_) => Error::Protocol("Oracle broke off the call without an error message".to_string()),
            Err(error) => error,
        }
    }
}

impl ConnectionInner {
    async fn read_packets<T>(&mut self, first: Bytes, mut parse: impl FnMut(&[u8]) -> Result<T>) -> Result<Read<T>> {
        if is_marker(&first) {
            return Ok(Read::Marker(first));
        }
        let ends_flagged = self.capabilities.supports_end_of_response;
        let mut payload = payload_of(&first)?.to_vec();
        let mut flag = flagged_end(&payload);
        // Below this many bytes the parser is known to run short.
        let mut want = 0;
        loop {
            let try_now = flag
                || match ends_flagged {
                    true => payload.len() > 2 && payload.last() == Some(&(MessageType::EndOfResponse as u8)),
                    false => payload.len() >= want,
                };
            if try_now {
                match parse(&payload) {
                    Err(Error::BufferUnderflow { needed, available }) if !flag => {
                        want = payload.len() + needed.saturating_sub(available).max(1);
                    }
                    Err(Error::BufferUnderflow { .. }) => {
                        return Err(Error::Protocol("Oracle's response ended inside a message".to_string()));
                    }
                    Err(Error::FlushOutBinds) => {
                        self.send_flush_out_binds().await?;
                        want = payload.len() + 1;
                        flag = false;
                    }
                    result => return Ok(Read::Answer(result)),
                }
            }
            let next = self.receive().await?;
            if is_marker(&next) {
                return Ok(Read::Marker(next));
            }
            let more = payload_of(&next)?;
            flag = flagged_end(more);
            // Each packet repeats the data flags.
            payload.extend_from_slice(&more[2..]);
        }
    }

    /// The server's "flush out binds" (19), answered in kind: what it then
    /// sends is the rest of the response (python-oracledb does the same).
    async fn send_flush_out_binds(&mut self) -> Result<()> {
        let mut buf = WriteBuffer::with_capacity(PACKET_HEADER_SIZE + 3);
        let length = PACKET_HEADER_SIZE + 3;
        if self.large_sdu {
            buf.write_u32_be(length as u32)?;
        } else {
            buf.write_u16_be(length as u16)?;
            buf.write_u16_be(0)?; // packet checksum
        }
        buf.write_u8(PacketType::Data as u8)?;
        buf.write_u8(0)?; // flags
        buf.write_u16_be(0)?; // header checksum
        buf.write_u16_be(0)?; // data flags
        buf.write_u8(MessageType::FlushOutBinds as u8)?;
        self.send(buf.as_slice()).await
    }
}
