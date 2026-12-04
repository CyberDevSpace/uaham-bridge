//! The WSJT-X UDP protocol, as far as the bridge needs it.
//!
//! `NetworkMessage.hpp` in WSJT-X: every datagram starts with the magic number
//! `0xADBCCBDA`, a schema number and a message type, all big-endian 32-bit;
//! strings are UTF-8 with a 32-bit length, `0xFFFFFFFF` meaning null. JTDX and
//! WSJT-Z speak the same protocol.

pub const MAGIC: [u8; 4] = [0xAD, 0xBC, 0xCB, 0xDA];

/// Message type 12: a contact was logged, as one ADIF record.
pub const LOGGED_ADIF: u32 = 12;

/// What one datagram says.
#[derive(Debug, PartialEq, Eq)]
pub struct Packet {
    pub kind: u32,
    /// The sending program's id: `WSJT-X`, `JTDX`, or what `--rig-name` made it.
    pub id: String,
    /// The ADIF record of a [`LOGGED_ADIF`] message.
    pub adif: Option<String>,
}

pub fn is_wsjtx(data: &[u8]) -> bool {
    data.len() >= 12 && data[..4] == MAGIC
}

/// The packet, or `None` if this is not WSJT-X's protocol.
pub fn parse(data: &[u8]) -> Option<Packet> {
    if !is_wsjtx(data) {
        return None;
    }
    let kind = u32::from_be_bytes(data[8..12].try_into().ok()?);
    let (id, next) = read_string(data, 12)?;
    let adif = if kind == LOGGED_ADIF {
        read_string(data, next).map(|(s, _)| s)
    } else {
        None
    };
    Some(Packet { kind, id, adif })
}

/// A length-prefixed string at `offset`, and where the next field starts.
fn read_string(data: &[u8], offset: usize) -> Option<(String, usize)> {
    let len = u32::from_be_bytes(data.get(offset..offset + 4)?.try_into().ok()?);
    let start = offset + 4;
    if len == u32::MAX {
        return Some((String::new(), start));
    }
    let end = start.checked_add(len as usize)?;
    let bytes = data.get(start..end)?;
    Some((String::from_utf8_lossy(bytes).into_owned(), end))
}

#[cfg(test)]
pub(crate) fn encode(kind: u32, id: &str, adif: Option<&str>) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&2u32.to_be_bytes());
    out.extend_from_slice(&kind.to_be_bytes());
    for s in std::iter::once(id).chain(adif) {
        out.extend_from_slice(&(s.len() as u32).to_be_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_logged_adif_message() {
        let packet = parse(&encode(LOGGED_ADIF, "WSJT-X", Some("<call:4>UR3P<EOR>"))).unwrap();
        assert_eq!(packet.kind, LOGGED_ADIF);
        assert_eq!(packet.id, "WSJT-X");
        assert_eq!(packet.adif.as_deref(), Some("<call:4>UR3P<EOR>"));
    }

    #[test]
    fn reads_a_heartbeat_captured_from_the_air() {
        // The first datagram ft-station sent on 2026-12-04: a heartbeat.
        let data = hex::decode(
            "adbccbda00000002000000000000000a66742d73746174696f6e00000003000000053\
            02e312e3000000000",
        )
        .unwrap();
        let packet = parse(&data).unwrap();
        assert_eq!(packet.kind, 0, "a heartbeat");
        assert_eq!(packet.id, "ft-station");
        assert_eq!(packet.adif, None);
    }

    #[test]
    fn anything_else_is_not_wsjtx() {
        assert_eq!(parse(b"<?xml version=\"1.0\"?><contactinfo/>"), None);
        assert_eq!(parse(&MAGIC), None);
    }

    #[test]
    fn a_truncated_packet_is_refused_not_misread() {
        let mut data = encode(LOGGED_ADIF, "WSJT-X", Some("<call:4>UR3P<EOR>"));
        data.truncate(data.len() - 3);
        assert_eq!(parse(&data).unwrap().adif, None);
    }
}
