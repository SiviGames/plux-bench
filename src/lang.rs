//! Two-language user interface: Ukrainian and English.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Uk,
}

impl Lang {
    /// Picks the string for this language.
    pub fn pick<'a>(self, en: &'a str, uk: &'a str) -> &'a str {
        match self {
            Lang::En => en,
            Lang::Uk => uk,
        }
    }

    pub fn code(self) -> &'static str {
        self.pick("en", "uk")
    }

    pub fn parse(s: &str) -> Option<Lang> {
        match s.to_ascii_lowercase().as_str() {
            "en" => Some(Lang::En),
            "uk" | "ua" => Some(Lang::Uk),
            _ => None,
        }
    }
}
