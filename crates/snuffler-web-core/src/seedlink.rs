//! `SeedLink` selector normalization and incremental packet framing.

/// A `SeedLink` 4 header: `SE`, format, subformat, payload length, sequence number
/// and the station-id length; the station id and the payload follow.
const V4_FIXED_HEADER_BYTES: usize = 17;
/// Maximum incomplete packet retained between WebSocket messages.
pub const MAX_FRAME_BUFFER_BYTES: usize = 8 * 1024 * 1024;

/// Why a `SeedLink` stream cannot go on.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// The server answered a handshake command, such as the station or the selector, with
    /// an error.
    #[error("the SeedLink server refused the request: {reply}")]
    Refused {
        /// The server's own line, such as `ERROR ARGUMENTS invalid station`.
        reply: String,
    },
    /// A v4 header advertised a packet larger than the framing bound.
    #[error("a SeedLink packet advertises {announced} bytes; framing limit is {limit} bytes")]
    Oversized {
        /// Header plus station identifier and payload.
        announced: usize,
        /// Maximum incomplete packet size.
        limit: usize,
    },
    /// Complete records in one WebSocket message exceed the ingest bound.
    #[error("a SeedLink message contains {actual} payload bytes; ingest limit is {limit} bytes")]
    PayloadOversized {
        /// Payload bytes decoded from complete packets.
        actual: usize,
        /// Maximum payload returned by one framing pass.
        limit: usize,
    },
}

/// Converts classic `LLCCC.T` selectors into `SeedLink` 4 selector syntax.
///
/// The location code `LL` may be left out, for any location, or be `--` for a blank one.
pub fn v4_selectors(selectors: &str) -> String {
    selectors
        .split(|character: char| character == ',' || character.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .map(v4_selector)
        .collect::<Vec<_>>()
        .join(" ")
}

fn v4_selector(selector: &str) -> String {
    let selector = selector.trim();
    if selector.contains('_') {
        return selector.to_owned();
    }
    let channel = selector
        .split_once('.')
        .map_or(selector, |(channel, _format)| channel);
    let (location, channel) = channel
        .len()
        .checked_sub(3)
        .filter(|&location_len| location_len > 0)
        .and_then(|location_len| channel.split_at_checked(location_len))
        .unwrap_or(("*", channel));
    let location = location.trim_matches('-');
    let mut characters = channel.chars();
    let band = characters.next().unwrap_or('*');
    let source = characters.next().unwrap_or('*');
    let subsource = characters.next().unwrap_or('*');
    format!("{location}_{band}_{source}_{subsource}.2D")
}

fn is_v4_header(bytes: &[u8]) -> bool {
    bytes.len() >= V4_FIXED_HEADER_BYTES
        && bytes.first() == Some(&b'S')
        && bytes.get(1) == Some(&b'E')
        && bytes.get(2).is_some_and(u8::is_ascii_alphanumeric)
        && bytes.get(3).is_some_and(u8::is_ascii_alphanumeric)
}

/// Whether these bytes, too few for a header, may still become one.
fn is_partial_header(bytes: &[u8]) -> bool {
    bytes.len() < V4_FIXED_HEADER_BYTES && (bytes.starts_with(b"SE") || b"SE".starts_with(bytes))
}

/// Removes complete `SeedLink` packets from `buffer` and returns their miniSEED payloads.
///
/// Before the first packet, the server answers each handshake command with a line of text.
/// Those lines are removed too.
/// An incomplete trailing packet or line stays buffered so the next WebSocket message can
/// finish it.
///
/// # Errors
///
/// Returns [`FrameError`] when the server refused a handshake command, or when one packet or
/// the aggregate decoded payload exceeds the bound.
pub fn drain_records(buffer: &mut Vec<u8>) -> Result<Vec<u8>, FrameError> {
    // A consumed-bytes cursor with one drain at the end: a WebSocket message
    // carries back-to-back packets, and per-packet drains would make each message
    // quadratic in its packet count.
    let mut records = Vec::new();
    let mut cursor = 0_usize;
    loop {
        let bytes = buffer.get(cursor..).unwrap_or_default();
        if is_partial_header(bytes) {
            break;
        }
        if !is_v4_header(bytes) {
            // Handshake reply
            let Some(line) = bytes
                .split_inclusive(|&byte| byte == b'\n')
                .next()
                .filter(|line| line.ends_with(b"\n"))
            else {
                break;
            };
            if line.starts_with(b"ERROR") {
                return Err(FrameError::Refused {
                    reply: String::from_utf8_lossy(line).trim_end().to_owned(),
                });
            }
            cursor = cursor.saturating_add(line.len());
        } else {
            // SeedLink 4 packet
            let Some(length_bytes) = bytes
                .get(4..8)
                .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            else {
                cursor = cursor.saturating_add(1);
                continue;
            };
            let Ok(payload_len) = usize::try_from(u32::from_le_bytes(length_bytes)) else {
                cursor = cursor.saturating_add(1);
                continue;
            };
            let Some(station_len) = bytes.get(16).copied().map(usize::from) else {
                break;
            };
            let packet_len = V4_FIXED_HEADER_BYTES
                .saturating_add(station_len)
                .saturating_add(payload_len);
            if packet_len > MAX_FRAME_BUFFER_BYTES {
                buffer.drain(..cursor.min(buffer.len()));
                return Err(FrameError::Oversized {
                    announced: packet_len,
                    limit: MAX_FRAME_BUFFER_BYTES,
                });
            }
            if bytes.len() < packet_len {
                break;
            }
            // Only miniSEED 2 and 3 data packets (`2D`, `3D`) carry records.
            if matches!(bytes.get(2), Some(b'2' | b'3')) && bytes.get(3) == Some(&b'D') {
                let payload_start = V4_FIXED_HEADER_BYTES + station_len;
                if let Some(payload) = bytes.get(payload_start..packet_len) {
                    let actual = records.len().saturating_add(payload.len());
                    if actual > MAX_FRAME_BUFFER_BYTES {
                        buffer.drain(..cursor.min(buffer.len()));
                        return Err(FrameError::PayloadOversized {
                            actual,
                            limit: MAX_FRAME_BUFFER_BYTES,
                        });
                    }
                    records.extend_from_slice(payload);
                }
            }
            cursor = cursor.saturating_add(packet_len);
        }
    }
    buffer.drain(..cursor.min(buffer.len()));
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::{FrameError, MAX_FRAME_BUFFER_BYTES, drain_records, v4_selectors};

    /// A miniSEED 2 data packet of the station `STA`.
    fn packet(payload: &[u8]) -> Vec<u8> {
        let payload_len = u32::try_from(payload.len()).unwrap_or(u32::MAX);
        let mut packet = b"SE2D".to_vec();
        packet.extend_from_slice(&payload_len.to_le_bytes());
        packet.extend_from_slice(&[0; 8]);
        packet.push(3);
        packet.extend_from_slice(b"STA");
        packet.extend_from_slice(payload);
        packet
    }

    #[test]
    fn normalizes_classic_selectors() {
        assert_eq!(v4_selectors("BH?, HHZ.D"), "*_B_H_?.2D *_H_H_Z.2D");
        assert_eq!(v4_selectors("XX_STA_00_B_H_Z.2D"), "XX_STA_00_B_H_Z.2D");
    }

    #[test]
    fn a_classic_selector_keeps_its_location_code() {
        assert_eq!(
            v4_selectors("00BHZ 10BH?.D ??HHZ"),
            "00_B_H_Z.2D 10_B_H_?.2D ??_H_H_Z.2D"
        );
        assert_eq!(v4_selectors("--BHZ"), "_B_H_Z.2D", "a blank location");
        assert_eq!(
            v4_selectors("é"),
            "*_é_*_*.2D",
            "a typo is no reason to panic"
        );
    }

    /// The replies of a server that accepts the handshake, in front of its first packet.
    #[test]
    fn handshake_replies_are_no_records() {
        let mut stream = b"SeedLink v4.0 (RingServer/4.5.6) :: SLPROTO:4.0 SLPROTO:3.1\r\n\
            SED Example Ring Server\r\nOK\r\nOK\r\nOK\r\nOK\r\n"
            .to_vec();
        stream.extend_from_slice(&packet(&[b'\n'; 512]));

        // However the bytes are split into messages, only the packet's payload comes out.
        for split in 0..stream.len() {
            let (first, second) = stream.split_at(split);
            let mut buffer = first.to_vec();
            let mut records = drain_records(&mut buffer).unwrap_or_default();
            buffer.extend_from_slice(second);
            records.extend(drain_records(&mut buffer).unwrap_or_default());
            assert_eq!(records, vec![b'\n'; 512], "split at {split}");
            assert_eq!(buffer, Vec::<u8>::new(), "split at {split}");
        }
    }

    #[test]
    fn a_refused_command_reports_the_reply_of_the_server() {
        let mut buffer = b"SeedLink v4.0\r\nExample\r\nOK\r\nERROR ARGUM".to_vec();
        assert_eq!(drain_records(&mut buffer), Ok(Vec::new()));

        buffer.extend_from_slice(b"ENTS no such station\r\nOK\r\n");
        assert_eq!(
            drain_records(&mut buffer),
            Err(FrameError::Refused {
                reply: "ERROR ARGUMENTS no such station".to_owned()
            })
        );
    }

    #[test]
    fn retains_a_v4_packet_split_across_messages() {
        let payload = [1, 2, 3, 4];
        let mut buffer = packet(&payload);
        let tail = buffer.split_off(buffer.len() - 2);

        assert!(drain_records(&mut buffer).is_ok_and(|records| records.is_empty()));
        buffer.extend_from_slice(&tail);
        assert_eq!(drain_records(&mut buffer), Ok(payload.to_vec()));
        assert_eq!(buffer, Vec::<u8>::new());
    }

    #[test]
    fn rejects_an_incomplete_v4_packet_beyond_the_framing_bound() {
        let payload_len = u32::try_from(MAX_FRAME_BUFFER_BYTES).unwrap_or(u32::MAX);
        let mut packet = b"SE2D".to_vec();
        packet.extend_from_slice(&payload_len.to_le_bytes());
        packet.extend_from_slice(&[0; 8]);
        packet.push(0);

        assert!(matches!(
            drain_records(&mut packet),
            Err(FrameError::Oversized { .. })
        ));
    }

    #[test]
    fn rejects_aggregate_complete_records_beyond_the_ingest_bound() {
        let mut buffer = packet(&[7; 512]).repeat(MAX_FRAME_BUFFER_BYTES / 512 + 1);

        assert!(matches!(
            drain_records(&mut buffer),
            Err(FrameError::PayloadOversized { .. })
        ));
    }
}
