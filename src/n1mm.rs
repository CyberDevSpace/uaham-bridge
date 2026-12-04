//! N1MM+ Logger's UDP broadcasts.
//!
//! N1MM+ sends one XML document per datagram to the addresses set under
//! Config → Configure Ports… → Broadcast Data
//! (<https://n1mmwp.hamdocs.com/appendices/external-udp-broadcasts/>). A logged
//! contact is `<contactinfo>`, a deleted one `<contactdelete>`; an edit is sent
//! as a `<contactdelete>` followed by a `<contactreplace>`. The radio, spots and
//! the score come as other documents when their boxes are ticked.
//!
//! What a real one looks like is `tests/fixtures/n1mm_contactinfo.xml`, captured
//! from N1MM+ on 2026-12-04: `timestamp` is UTC, `rxfreq` and `txfreq` count
//! tens of hertz (`1420000` is 14 200.00 kHz), `band` is a label in MHz that
//! may carry a local decimal comma (`3,5`), and `mode` is N1MM+'s own name,
//! `USB` rather than `SSB`. The documentation does not say which zone the
//! timestamp is in; the capture shows UTC (13:25 on a clock reading 15:25 EET).

use crate::bands::band_for_khz;
use crate::qso::{Qso, unshift_integer, utc_now};

/// What one broadcast says.
#[derive(Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // one per datagram, gone a moment later
pub enum Message {
    /// A contact was logged.
    Contact(Qso),
    /// A contact was changed in N1MM+. The callsign is the one it has now.
    Replaced { call: String },
    /// A contact was deleted in N1MM+.
    Deleted { call: String },
    /// Any other broadcast: the radio, a spot, the score…
    Other(String),
}

/// Whether a datagram looks like N1MM+'s XML at all.
pub fn is_n1mm(data: &[u8]) -> bool {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    data.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<')
}

/// The broadcast, or `None` if it is not well-formed XML.
pub fn parse(data: &[u8]) -> Option<Message> {
    let text = String::from_utf8_lossy(data);
    let text = text.trim_start_matches('\u{feff}').trim();
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    let get = |name: &str| {
        root.children()
            .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case(name))
            .and_then(|n| n.text())
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    };

    Some(match root.tag_name().name().to_ascii_lowercase().as_str() {
        "contactinfo" => {
            let call = get("call").to_uppercase();
            if call.is_empty() {
                return None;
            }
            let frequency = [get("txfreq"), get("rxfreq")]
                .iter()
                .find_map(|f| unshift_integer(f, 2))
                .unwrap_or_default();
            let band = frequency
                .parse::<f64>()
                .ok()
                .and_then(band_for_khz)
                .or_else(|| band_from_mhz(&get("band")))
                .unwrap_or_default()
                .to_string();
            Message::Contact(Qso {
                worked_callsign: call,
                band,
                frequency,
                mode: mode(&get("mode")),
                rst_sent: get("snt"),
                rst_recv: get("rcv"),
                worked_grid: get("gridsquare").to_uppercase(),
                worked_at: worked_at(&get("timestamp")).unwrap_or_else(utc_now),
                activator_callsign: get("mycall").to_uppercase(),
                raw_adif: String::new(),
            })
        }
        "contactreplace" => Message::Replaced {
            call: get("call").to_uppercase(),
        },
        "contactdelete" => Message::Deleted {
            call: get("call").to_uppercase(),
        },
        other => Message::Other(other.to_string()),
    })
}

/// N1MM+'s mode as the platform logs it. N1MM+ names the sideband; the log
/// keeps SSB, as ADIF does.
fn mode(raw: &str) -> String {
    match raw.trim().to_uppercase().as_str() {
        "USB" | "LSB" => "SSB".to_string(),
        other => other.to_string(),
    }
}

/// `2026-12-04 13:25:04`, which N1MM+ writes in UTC, as RFC 3339.
fn worked_at(raw: &str) -> Option<String> {
    let at = chrono::NaiveDateTime::parse_from_str(raw.trim(), "%Y-%m-%d %H:%M:%S").ok()?;
    Some(at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// The band from N1MM+'s `<band>`, in MHz, for a contact logged with no
/// frequency. N1MM+ names a band by the bottom of it, which for 30, 17 and 12
/// metres is below where the band starts, so this is a table, not arithmetic.
fn band_from_mhz(raw: &str) -> Option<&'static str> {
    Some(match raw.trim().replace(',', ".").as_str() {
        "1.8" => "160m",
        "3.5" => "80m",
        "5" => "60m",
        "7" => "40m",
        "10" => "30m",
        "14" => "20m",
        "18" => "17m",
        "21" => "15m",
        "24" => "12m",
        "28" => "10m",
        "50" => "6m",
        "70" => "4m",
        "144" => "2m",
        "222" => "1.25m",
        "420" | "432" => "70cm",
        "902" => "33cm",
        "1240" | "1296" => "23cm",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPTURED: &[u8] = include_bytes!("../tests/fixtures/n1mm_contactinfo.xml");

    #[test]
    fn reads_the_contact_n1mm_sent() {
        assert!(is_n1mm(CAPTURED));
        let Some(Message::Contact(qso)) = parse(CAPTURED) else {
            panic!("not a contact")
        };
        assert_eq!(qso.worked_callsign, "UR3PK2");
        assert_eq!(qso.band, "20m");
        assert_eq!(qso.frequency, "14200");
        assert_eq!(qso.mode, "SSB");
        assert_eq!(qso.rst_sent, "59");
        assert_eq!(qso.rst_recv, "59");
        assert_eq!(qso.worked_grid, "");
        assert_eq!(qso.worked_at, "2026-12-04T13:25:04Z");
        assert_eq!(qso.activator_callsign, "EN40CNP");
    }

    #[test]
    fn edits_and_deletions_are_told_apart() {
        let replaced =
            b"<?xml version=\"1.0\"?><contactreplace><call>ur3pk1</call></contactreplace>";
        assert_eq!(
            parse(replaced),
            Some(Message::Replaced {
                call: "UR3PK1".into()
            })
        );
        let deleted = b"<contactdelete><call>UR3PK1</call></contactdelete>";
        assert_eq!(
            parse(deleted),
            Some(Message::Deleted {
                call: "UR3PK1".into()
            })
        );
        let radio = b"<RadioInfo><Freq>1420000</Freq></RadioInfo>";
        assert_eq!(parse(radio), Some(Message::Other("radioinfo".into())));
    }

    #[test]
    fn a_contact_with_no_frequency_takes_the_band_from_band() {
        let comma = b"<contactinfo><call>UR3P</call><band>3,5</band></contactinfo>";
        let Some(Message::Contact(qso)) = parse(comma) else {
            panic!()
        };
        assert_eq!(qso.band, "80m");
        let xml = b"<contactinfo><call>UR3P</call><band>10</band><mode>CW</mode>\
            <timestamp>2026-12-04 13:25:04</timestamp></contactinfo>";
        let Some(Message::Contact(qso)) = parse(xml) else {
            panic!()
        };
        assert_eq!(qso.band, "30m");
        assert_eq!(qso.frequency, "");
        assert_eq!(qso.mode, "CW");
    }

    #[test]
    fn a_digital_contact_keeps_its_mode_and_fraction_of_a_kilohertz() {
        let xml = b"<contactinfo><call>JG3TRB</call><rxfreq>1810261</rxfreq><txfreq>1810261</txfreq>\
            <mode>FT8</mode><snt>-03</snt><rcv>+11</rcv><gridsquare>pm74</gridsquare></contactinfo>";
        let Some(Message::Contact(qso)) = parse(xml) else {
            panic!()
        };
        assert_eq!(qso.frequency, "18102.61");
        assert_eq!(qso.band, "17m");
        assert_eq!(qso.mode, "FT8");
        assert_eq!(qso.worked_grid, "PM74");
    }

    #[test]
    fn a_contact_without_a_callsign_or_broken_xml_is_nothing() {
        assert_eq!(parse(b"<contactinfo><call></call></contactinfo>"), None);
        assert_eq!(parse(b"<contactinfo><call>UR3P"), None);
        assert!(!is_n1mm(b"\xad\xbc\xcb\xda"));
    }
}
