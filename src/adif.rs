//! The one ADIF record WSJT-X sends with every logged contact.
//!
//! Read field by field, each value by the length its tag declares (ADIF 3.1.7,
//! §II.B.1, <https://adif.org/317/ADIF_317.htm>). The Go bridge matched a
//! regular expression up to the next `<`, which cut a comment holding a `<` and
//! read whatever followed it as fields of its own.

use crate::bands::band_for_khz;
use crate::qso::{Qso, shift_decimal, utc_now};

/// The fields of a record, names upper-cased, values trimmed. The header, if
/// any, is skipped; reading stops at `<EOR>`.
pub fn fields(text: &str) -> Vec<(String, String)> {
    let mut rest = match find_ignore_case(text, "<eoh>") {
        Some(at) => &text[at + 5..],
        None => text,
    };
    let mut out = Vec::new();
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let spec = &rest[..gt];
        rest = &rest[gt + 1..];

        let mut parts = spec.split(':');
        let name = parts.next().unwrap_or("").trim().to_ascii_uppercase();
        if name == "EOR" {
            break;
        }
        let Some(len) = parts.next().and_then(|l| l.trim().parse::<usize>().ok()) else {
            continue;
        };
        let value = take_value(rest, len);
        rest = &rest[value.len()..];
        out.push((name, value.trim().to_string()));
    }
    out
}

/// `len` characters of `rest`, or `len` bytes where that is what the writer
/// meant.
///
/// ADIF counts characters, and WSJT-X writes them so; other programs count the
/// bytes of UTF-8 text. The two agree for ASCII. Where they differ, the reading
/// that ends where the next tag starts is the one the writer used.
fn take_value(rest: &str, len: usize) -> &str {
    let by_chars = rest.char_indices().nth(len).map_or(rest.len(), |(i, _)| i);
    let by_bytes = (len <= rest.len() && rest.is_char_boundary(len)).then_some(len);
    let ends_cleanly = |end: usize| {
        let after = rest[end..].trim_start();
        after.is_empty() || after.starts_with('<')
    };
    match by_bytes {
        Some(bytes) if bytes != by_chars && ends_cleanly(bytes) && !ends_cleanly(by_chars) => {
            &rest[..bytes]
        }
        _ => &rest[..by_chars],
    }
}

fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    haystack.to_ascii_lowercase().find(needle)
}

/// The contact in an ADIF record, or `None` if it names no callsign.
pub fn qso_from_adif(adif: &str) -> Option<Qso> {
    let mut qso = Qso {
        raw_adif: adif.to_string(),
        ..Default::default()
    };
    let (mut date, mut time, mut submode) = (String::new(), String::new(), String::new());

    for (name, value) in fields(adif) {
        match name.as_str() {
            "CALL" => qso.worked_callsign = value.to_uppercase(),
            "BAND" => qso.band = value.to_lowercase(),
            "FREQ" => qso.frequency = shift_decimal(&value, 3).unwrap_or_default(),
            "MODE" => qso.mode = value.to_uppercase(),
            "SUBMODE" => submode = value.to_uppercase(),
            "RST_SENT" => qso.rst_sent = value,
            "RST_RCVD" => qso.rst_recv = value,
            "GRIDSQUARE" => qso.worked_grid = value.to_uppercase(),
            "STATION_CALLSIGN" => qso.activator_callsign = value.to_uppercase(),
            "QSO_DATE" => date = value,
            "TIME_ON" => time = value,
            _ => {}
        }
    }
    if qso.worked_callsign.is_empty() {
        return None;
    }

    // FT4, FT2, JS8 and Q65 are not modes in ADIF but submodes of MFSK, and
    // MODE alone files them all as "MFSK". Only MFSK is unfolded: SSB carries
    // USB or LSB as its submode, and nobody logs those as modes.
    if qso.mode == "MFSK" && !submode.is_empty() {
        qso.mode = submode;
    }
    if qso.band.is_empty()
        && let Ok(khz) = qso.frequency.parse::<f64>()
    {
        qso.band = band_for_khz(khz).unwrap_or_default().to_string();
    }
    qso.worked_at = worked_at(&date, &time).unwrap_or_else(utc_now);
    Some(qso)
}

/// `20261204` and `1325` or `132504`, as RFC 3339 UTC.
fn worked_at(date: &str, time: &str) -> Option<String> {
    let time = match time.len() {
        4 => format!("{time}00"),
        6 => time.to_string(),
        _ => return None,
    };
    let at =
        chrono::NaiveDateTime::parse_from_str(&format!("{date}{time}"), "%Y%m%d%H%M%S").ok()?;
    Some(at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WSJTX: &str = "<adif_ver:5>3.1.0\n<programid:6>WSJT-X\n<EOH>\n\
        <call:5>R7IW <gridsquare:4>LN35 <mode:3>FT8 <rst_sent:3>-15 <rst_rcvd:3>-03 \
        <qso_date:8>20261204 <time_on:6>132504 <qso_date_off:8>20261204 <time_off:6>132630 \
        <band:3>20m <freq:9>14.075512 <station_callsign:7>EN40CNP <my_gridsquare:6>KO50ab \
        <comment:12>hello <world <EOR>";

    #[test]
    fn reads_a_record_from_wsjtx() {
        let qso = qso_from_adif(WSJTX).unwrap();
        assert_eq!(qso.worked_callsign, "R7IW");
        assert_eq!(qso.worked_grid, "LN35");
        assert_eq!(qso.mode, "FT8");
        assert_eq!(qso.rst_sent, "-15");
        assert_eq!(qso.rst_recv, "-03");
        assert_eq!(qso.band, "20m");
        assert_eq!(qso.frequency, "14075.512");
        assert_eq!(qso.activator_callsign, "EN40CNP");
        assert_eq!(qso.worked_at, "2026-12-04T13:25:04Z");
    }

    #[test]
    fn a_value_is_as_long_as_its_tag_says() {
        let got = fields("<comment:7>a <b> c<call:4>UR3P<EOR>");
        assert_eq!(
            got,
            vec![
                ("COMMENT".into(), "a <b> c".into()),
                ("CALL".into(), "UR3P".into())
            ]
        );
    }

    #[test]
    fn a_length_may_count_bytes_or_characters() {
        // «Київ» is four characters and eight bytes.
        let chars = fields("<qth:4>Київ <call:4>UR3P");
        let bytes = fields("<qth:8>Київ <call:4>UR3P");
        assert_eq!(chars, bytes);
        assert_eq!(chars[0], ("QTH".into(), "Київ".into()));
        assert_eq!(chars[1], ("CALL".into(), "UR3P".into()));
    }

    #[test]
    fn ft4_is_a_submode_of_mfsk() {
        let qso = qso_from_adif("<call:4>UR3P<mode:4>MFSK<submode:3>FT4<band:3>40m<EOR>").unwrap();
        assert_eq!(qso.mode, "FT4");
        let ssb = qso_from_adif("<call:4>UR3P<mode:3>SSB<submode:3>USB<EOR>").unwrap();
        assert_eq!(ssb.mode, "SSB");
    }

    #[test]
    fn the_band_comes_from_the_frequency_when_missing() {
        let qso = qso_from_adif("<call:4>UR3P<freq:5>7.074<mode:3>FT8<EOR>").unwrap();
        assert_eq!(qso.band, "40m");
        assert_eq!(qso.frequency, "7074");
    }

    #[test]
    fn a_record_without_a_callsign_is_no_contact() {
        assert_eq!(qso_from_adif("<band:3>20m<mode:3>FT8<EOR>"), None);
    }

    #[test]
    fn a_contact_without_a_time_is_stamped_now() {
        let qso = qso_from_adif("<call:4>UR3P<EOR>").unwrap();
        assert!(
            qso.worked_at.ends_with('Z') && qso.worked_at.len() == 20,
            "{}",
            qso.worked_at
        );
    }
}
