//! Turns a user pattern into a compiled regex and matches it against lines.
//!
//! Matching is done on raw bytes so a file that isn't valid UTF-8 doesn't
//! crash the search.

use regex::bytes::{Regex, RegexBuilder};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaseMode {
    /// Case-insensitive unless the pattern itself contains an uppercase
    /// letter. This is the default and matches ripgrep's behaviour.
    Smart,
    Insensitive,
    Sensitive,
}

pub struct MatchOptions {
    pub case: CaseMode,
    /// Treat the pattern as a literal string, not a regex.
    pub fixed_strings: bool,
    /// Only match when the pattern sits on word boundaries.
    pub word: bool,
}

pub struct Matcher {
    re: Regex,
}

impl Matcher {
    pub fn new(pattern: &str, opts: &MatchOptions) -> Result<Self, regex::Error> {
        let mut pat = if opts.fixed_strings {
            regex::escape(pattern)
        } else {
            pattern.to_string()
        };
        if opts.word {
            pat = format!(r"\b(?:{pat})\b");
        }
        let insensitive = match opts.case {
            CaseMode::Insensitive => true,
            CaseMode::Sensitive => false,
            CaseMode::Smart => !has_uppercase(pattern),
        };
        let re = RegexBuilder::new(&pat)
            .case_insensitive(insensitive)
            .build()?;
        Ok(Self { re })
    }

    pub fn is_match(&self, line: &[u8]) -> bool {
        self.re.is_match(line)
    }

    /// Byte ranges of every non-overlapping match in `line`, in order. Used
    /// to highlight the matched spans when printing.
    pub fn match_ranges(&self, line: &[u8]) -> Vec<(usize, usize)> {
        self.re
            .find_iter(line)
            .map(|m| (m.start(), m.end()))
            .collect()
    }
}

/// Whether the pattern contains an uppercase letter that the user typed,
/// ignoring ones that are part of an escape like `\D` or `\W`. Smart-case
/// uses this to decide whether the search should be case-sensitive.
fn has_uppercase(pattern: &str) -> bool {
    let mut escaped = false;
    for c in pattern.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c.is_uppercase() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(case: CaseMode) -> MatchOptions {
        MatchOptions {
            case,
            fixed_strings: false,
            word: false,
        }
    }

    #[test]
    fn smart_case_is_insensitive_for_a_lowercase_pattern() {
        let m = Matcher::new("error", &opts(CaseMode::Smart)).unwrap();
        assert!(m.is_match(b"ERROR: boom"));
        assert!(m.is_match(b"an error here"));
    }

    #[test]
    fn smart_case_is_sensitive_once_the_pattern_has_uppercase() {
        let m = Matcher::new("Error", &opts(CaseMode::Smart)).unwrap();
        assert!(m.is_match(b"Error: boom"));
        assert!(!m.is_match(b"error: boom"));
    }

    #[test]
    fn an_escape_does_not_trip_smart_case() {
        // `\D` has an uppercase D, but the user didn't type a capital letter
        // to match, so the search should still be case-insensitive.
        assert!(!has_uppercase(r"\Door"));
        assert!(has_uppercase(r"\Door X"));
    }

    #[test]
    fn explicit_case_modes_override_the_pattern() {
        let insensitive = Matcher::new("Error", &opts(CaseMode::Insensitive)).unwrap();
        assert!(insensitive.is_match(b"error"));
        let sensitive = Matcher::new("error", &opts(CaseMode::Sensitive)).unwrap();
        assert!(!sensitive.is_match(b"ERROR"));
    }

    #[test]
    fn fixed_strings_escape_regex_metacharacters() {
        let opts = MatchOptions {
            case: CaseMode::Sensitive,
            fixed_strings: true,
            word: false,
        };
        let m = Matcher::new("a.b(c)", &opts).unwrap();
        assert!(m.is_match(b"literal a.b(c) here"));
        assert!(!m.is_match(b"axbXcX"));
    }

    #[test]
    fn word_mode_requires_boundaries() {
        let opts = MatchOptions {
            case: CaseMode::Sensitive,
            fixed_strings: false,
            word: true,
        };
        let m = Matcher::new("cat", &opts).unwrap();
        assert!(m.is_match(b"the cat sat"));
        assert!(!m.is_match(b"concatenate"));
    }

    #[test]
    fn match_ranges_finds_every_span() {
        let m = Matcher::new("ab", &opts(CaseMode::Sensitive)).unwrap();
        assert_eq!(m.match_ranges(b"ab xx ab"), vec![(0, 2), (6, 8)]);
    }
}
