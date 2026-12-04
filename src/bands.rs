//! Amateur bands by frequency.
//!
//! The edges are ADIF 3.1.7's, §III.B.4 «Band Enumeration»
//! (<https://adif.org/317/ADIF_317.htm>), the same table the platform keeps in
//! `frontend/src/utils/bandPlan.ts` and `BandResolver`. The platform logs the
//! band a contact arrives with, so the three have to agree.

/// `(low kHz, high kHz, ADIF band)`, first match wins.
const BANDS_KHZ: &[(f64, f64, &str)] = &[
    (135.7, 137.8, "2190m"),
    (472.0, 479.0, "630m"),
    (1800.0, 2000.0, "160m"),
    (3500.0, 4000.0, "80m"),
    (5060.0, 5450.0, "60m"),
    (7000.0, 7300.0, "40m"),
    (10100.0, 10150.0, "30m"),
    (14000.0, 14350.0, "20m"),
    (18068.0, 18168.0, "17m"),
    (21000.0, 21450.0, "15m"),
    (24890.0, 24990.0, "12m"),
    (28000.0, 29700.0, "10m"),
    (40000.0, 45000.0, "8m"),
    (50000.0, 54000.0, "6m"),
    (70000.0, 71000.0, "4m"),
    (144000.0, 148000.0, "2m"),
    (222000.0, 225000.0, "1.25m"),
    (420000.0, 450000.0, "70cm"),
    (902000.0, 928000.0, "33cm"),
    (1240000.0, 1300000.0, "23cm"),
    (2300000.0, 2450000.0, "13cm"),
    (3300000.0, 3500000.0, "9cm"),
    (5650000.0, 5925000.0, "6cm"),
    (10000000.0, 10500000.0, "3cm"),
];

/// The band a frequency in kHz falls in, or `None` outside every allocation.
///
/// No nearest guess: a frequency between bands is a contact that cannot be
/// logged as it stands, and a guessed band would put a wrong entry in a log.
pub fn band_for_khz(khz: f64) -> Option<&'static str> {
    if !khz.is_finite() || khz <= 0.0 {
        return None;
    }
    BANDS_KHZ
        .iter()
        .find(|(low, high, _)| khz >= *low && khz <= *high)
        .map(|(_, _, band)| *band)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_band_of_a_dial_frequency() {
        assert_eq!(band_for_khz(14074.0), Some("20m"));
        assert_eq!(band_for_khz(14200.0), Some("20m"));
        assert_eq!(band_for_khz(7047.5), Some("40m"));
        assert_eq!(band_for_khz(1840.0), Some("160m"));
        assert_eq!(band_for_khz(144174.0), Some("2m"));
    }

    #[test]
    fn a_frequency_between_bands_has_none() {
        assert_eq!(band_for_khz(15000.0), None);
        assert_eq!(band_for_khz(0.0), None);
        assert_eq!(band_for_khz(f64::NAN), None);
    }
}
