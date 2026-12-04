//! One contact, in the shape the platform's log page expects from the bridge.

use serde::Serialize;

/// What the bridge hands the browser, field for field what the Go bridge sent
/// (`frontend/src/hooks/useLocalBridge.ts`, `BridgeQso`). The log page posts it
/// to the API as it is, so a renamed field is a contact logged without it.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Qso {
    pub worked_callsign: String,
    /// ADIF band name, lower case: `20m`.
    pub band: String,
    /// kHz, as text: `14074` or `7047.5`. Empty when the logger sent none, and
    /// then left out, so the page falls back to the band's calling frequency.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub frequency: String,
    pub mode: String,
    pub rst_sent: String,
    pub rst_recv: String,
    pub worked_grid: String,
    /// UTC, RFC 3339: `2026-12-04T13:25:04Z`.
    pub worked_at: String,
    /// The station's own callsign as the logger knows it.
    pub activator_callsign: String,
    /// The ADIF record WSJT-X sent; empty for N1MM+, which sends no ADIF.
    pub raw_adif: String,
}

/// Which program the contact came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Wsjtx,
    N1mm,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Wsjtx => "WSJT-X",
            Source::N1mm => "N1MM+",
        }
    }
}

/// Now, in the format of [`Qso::worked_at`].
pub fn utc_now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// A decimal written with its point moved `places` to the right, as text.
///
/// Done on the digits, not in floating point: `50.31457 MHz` is `50314.57 kHz`,
/// and a float would print it as `50314.569999`. Trailing zeros go, so a round
/// frequency stays round. `None` for anything that is not a plain positive
/// decimal.
pub fn shift_decimal(value: &str, places: usize) -> Option<String> {
    let value = value.trim();
    let (int, frac) = value.split_once('.').unwrap_or((value, ""));
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    if !int.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut frac = frac.to_string();
    while frac.len() < places {
        frac.push('0');
    }
    let (moved, rest) = frac.split_at(places);
    let int = format!("{int}{moved}");
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let rest = rest.trim_end_matches('0');
    let out = if rest.is_empty() {
        int.to_string()
    } else {
        format!("{int}.{rest}")
    };
    if out.trim_matches(|c| c == '0' || c == '.').is_empty() {
        return None;
    }
    Some(out)
}

/// The same number with the point moved `places` to the left: tens of hertz to kHz.
pub fn unshift_integer(value: &str, places: usize) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let padded = format!("{value:0>width$}", width = places + 1);
    let (int, frac) = padded.split_at(padded.len() - places);
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let frac = frac.trim_end_matches('0');
    let out = if frac.is_empty() {
        int.to_string()
    } else {
        format!("{int}.{frac}")
    };
    if out == "0" {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn megahertz_become_kilohertz_without_rounding() {
        assert_eq!(shift_decimal("14.074000", 3).as_deref(), Some("14074"));
        assert_eq!(shift_decimal("50.31457", 3).as_deref(), Some("50314.57"));
        assert_eq!(shift_decimal("7", 3).as_deref(), Some("7000"));
        assert_eq!(shift_decimal("0.1375", 3).as_deref(), Some("137.5"));
        assert_eq!(shift_decimal("abc", 3), None);
        assert_eq!(shift_decimal("0", 3), None);
        assert_eq!(shift_decimal("", 3), None);
        assert_eq!(shift_decimal("-14.074", 3), None);
    }

    #[test]
    fn tens_of_hertz_become_kilohertz() {
        assert_eq!(unshift_integer("1420000", 2).as_deref(), Some("14200"));
        assert_eq!(unshift_integer("707450", 2).as_deref(), Some("7074.5"));
        assert_eq!(unshift_integer("1407412", 2).as_deref(), Some("14074.12"));
        assert_eq!(unshift_integer("0", 2), None);
        assert_eq!(unshift_integer("", 2), None);
        assert_eq!(unshift_integer("14.2", 2), None);
    }

    #[test]
    fn serializes_as_the_go_bridge_did() {
        let qso = Qso {
            worked_callsign: "UR3PK2".into(),
            band: "20m".into(),
            ..Default::default()
        };
        let json = serde_json::to_value(&qso).unwrap();
        assert_eq!(json["workedCallsign"], "UR3PK2");
        assert_eq!(json["band"], "20m");
        assert!(
            json.get("frequency").is_none(),
            "an empty frequency is left out"
        );
        for key in [
            "mode",
            "rstSent",
            "rstRecv",
            "workedGrid",
            "workedAt",
            "activatorCallsign",
            "rawAdif",
        ] {
            assert!(json.get(key).is_some(), "{key} is always there");
        }
    }
}
