//! CSS Text 4. Keep the two axes together so inherited styles and layout
//! always see the same combination, including the legacy shorthand names.
use crate::WhiteSpace::{self, *};

impl WhiteSpace {
    pub fn wraps(self) -> bool {
        matches!(self, Normal | PreWrap | PreLine | BreakSpaces)
    }

    pub fn preserves_breaks(self) -> bool {
        !matches!(self, Normal | Nowrap)
    }

    pub fn collapse(self) -> &'static str {
        match self {
            Normal | Nowrap => "collapse",
            Pre | PreWrap => "preserve",
            PreLine | PreserveBreaksNowrap => "preserve-breaks",
            BreakSpaces | BreakSpacesNowrap => "break-spaces",
        }
    }

    pub fn with_wrap(self, wrap: bool) -> Self {
        match (self, wrap) {
            (Normal | Nowrap, true) => Normal,
            (Normal | Nowrap, false) => Nowrap,
            (Pre | PreWrap, true) => PreWrap,
            (Pre | PreWrap, false) => Pre,
            (PreLine | PreserveBreaksNowrap, true) => PreLine,
            (PreLine | PreserveBreaksNowrap, false) => PreserveBreaksNowrap,
            (BreakSpaces | BreakSpacesNowrap, true) => BreakSpaces,
            (BreakSpaces | BreakSpacesNowrap, false) => BreakSpacesNowrap,
        }
    }

    pub fn css_text(self) -> &'static str {
        match self {
            Normal => "normal",
            Nowrap => "nowrap",
            Pre => "pre",
            PreWrap => "pre-wrap",
            PreLine => "pre-line",
            BreakSpaces => "break-spaces",
            PreserveBreaksNowrap => "preserve-breaks nowrap",
            BreakSpacesNowrap => "break-spaces nowrap",
        }
    }

    pub fn parse_declaration(self, property: &str, value: &str) -> Option<Self> {
        let value = value.to_ascii_lowercase();
        let mode = |word: &str| match word {
            "wrap" => Some(true),
            "nowrap" => Some(false),
            _ => None,
        };
        let collapse = |word: &str| match word {
            "collapse" => Some(Normal),
            "preserve" => Some(PreWrap),
            "preserve-breaks" => Some(PreLine),
            "break-spaces" => Some(BreakSpaces),
            _ => None,
        };
        match property {
            "text-wrap-mode" | "text-wrap" => return Some(self.with_wrap(mode(&value)?)),
            "white-space-collapse" => return Some(collapse(&value)?.with_wrap(self.wraps())),
            "white-space" => {}
            _ => return None,
        }
        match value.as_str() {
            "normal" => return Some(Normal),
            "pre" => return Some(Pre),
            "pre-wrap" => return Some(PreWrap),
            "pre-line" => return Some(PreLine),
            _ => {}
        }
        let mut words = value.split_ascii_whitespace();
        let first = words.next()?;
        let second = words.next();
        if words.next().is_some() {
            return None;
        }
        if let Some(wrap) = mode(first) {
            Some(collapse(second.unwrap_or("collapse"))?.with_wrap(wrap))
        } else {
            Some(collapse(first)?.with_wrap(mode(second.unwrap_or("wrap"))?))
        }
    }
}
