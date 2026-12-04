//! Ukrainian and English, side by side where they are used.
//!
//! The platform's rule: a system language that starts with `en` is English,
//! anything else is Ukrainian.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Uk,
    En,
}

impl Lang {
    /// The language set in the settings, or the system's.
    pub fn resolve(setting: Option<&str>) -> Lang {
        let code = setting
            .map(str::to_string)
            .or_else(sys_locale::get_locale)
            .unwrap_or_default();
        if code.to_ascii_lowercase().starts_with("en") {
            Lang::En
        } else {
            Lang::Uk
        }
    }

    /// The Ukrainian or the English text.
    pub fn t<'a>(self, uk: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Uk => uk,
            Lang::En => en,
        }
    }
}

/// «1 контакт», «2 контакти», «5 контактів».
pub fn uk_plural<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let (tens, units) = (n % 100, n % 10);
    if (11..=14).contains(&tens) {
        many
    } else if units == 1 {
        one
    } else if (2..=4).contains(&units) {
        few
    } else {
        many
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_only_for_english() {
        assert_eq!(Lang::resolve(Some("en-GB")), Lang::En);
        assert_eq!(Lang::resolve(Some("uk")), Lang::Uk);
        assert_eq!(Lang::resolve(Some("de-DE")), Lang::Uk);
    }

    #[test]
    fn ukrainian_plurals() {
        let f = |n| uk_plural(n, "зв'язок", "зв'язки", "зв'язків");
        assert_eq!(
            [f(1), f(2), f(5), f(11), f(21), f(22), f(25), f(111)],
            [
                "зв'язок",
                "зв'язки",
                "зв'язків",
                "зв'язків",
                "зв'язок",
                "зв'язки",
                "зв'язків",
                "зв'язків"
            ]
        );
    }
}
