//! Reads a file or stream and finds the lines that match.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use crate::matcher::Matcher;

pub struct LineMatch {
    pub line_number: u64,
    /// The line as raw bytes, without the trailing newline.
    pub text: Vec<u8>,
    /// Byte ranges of the matched spans within `text`.
    pub ranges: Vec<(usize, usize)>,
}

pub struct FileResult {
    pub matches: Vec<LineMatch>,
    /// True when the input looked binary and was skipped.
    pub binary: bool,
}

impl FileResult {
    fn empty() -> Self {
        Self {
            matches: Vec::new(),
            binary: false,
        }
    }
}

#[derive(Clone, Copy)]
pub struct SearchOptions {
    /// Return as soon as one match (or non-match, in inverted mode) is found,
    /// which is all the `-l` (files-with-matches) mode needs.
    pub stop_early: bool,
    /// Print the lines that don't match the pattern, like `grep -v`.
    pub invert: bool,
}

/// Search `data` line by line.
pub fn search_bytes(data: &[u8], matcher: &Matcher, opts: SearchOptions) -> FileResult {
    if data.is_empty() {
        return FileResult::empty();
    }
    // A NUL byte near the start is the usual signal that a file is binary;
    // searching it would just spray control characters at the terminal.
    let probe = &data[..data.len().min(8192)];
    if probe.contains(&0) {
        return FileResult {
            matches: Vec::new(),
            binary: true,
        };
    }

    // Drop a single trailing newline so a file ending in "\n" doesn't yield
    // a phantom empty final line.
    let data = data.strip_suffix(b"\n").unwrap_or(data);

    let mut matches = Vec::new();
    for (i, raw_line) in data.split(|&b| b == b'\n').enumerate() {
        // Tolerate Windows CRLF endings.
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let hit = matcher.is_match(line) != opts.invert;
        if hit {
            // Inverted lines have nothing meaningful to highlight, so don't
            // bother running the find iterator over them again.
            let ranges = if opts.invert { Vec::new() } else { matcher.match_ranges(line) };
            matches.push(LineMatch {
                line_number: (i + 1) as u64,
                text: line.to_vec(),
                ranges,
            });
            if opts.stop_early {
                break;
            }
        }
    }
    FileResult {
        matches,
        binary: false,
    }
}

pub fn search_file(path: &Path, matcher: &Matcher, opts: SearchOptions) -> io::Result<FileResult> {
    let data = fs::read(path)?;
    Ok(search_bytes(&data, matcher, opts))
}

pub fn search_stdin(matcher: &Matcher, opts: SearchOptions) -> io::Result<FileResult> {
    let mut data = Vec::new();
    io::stdin().lock().read_to_end(&mut data)?;
    Ok(search_bytes(&data, matcher, opts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matcher::{CaseMode, MatchOptions};

    fn matcher(pattern: &str) -> Matcher {
        Matcher::new(
            pattern,
            &MatchOptions {
                case: CaseMode::Sensitive,
                fixed_strings: false,
                word: false,
            },
        )
        .unwrap()
    }

    fn defaults() -> SearchOptions {
        SearchOptions { stop_early: false, invert: false }
    }

    #[test]
    fn finds_matching_lines_with_one_based_numbers() {
        let m = matcher("cat");
        let r = search_bytes(b"a dog\na cat\nthe cat sat\n", &m, defaults());
        assert_eq!(r.matches.len(), 2);
        assert_eq!(r.matches[0].line_number, 2);
        assert_eq!(r.matches[1].line_number, 3);
    }

    #[test]
    fn no_phantom_line_for_a_trailing_newline() {
        let m = matcher(".*");
        let r = search_bytes(b"one\ntwo\n", &m, defaults());
        assert_eq!(r.matches.len(), 2);
    }

    #[test]
    fn stop_early_returns_after_the_first_hit() {
        let m = matcher("x");
        let r = search_bytes(b"x\nx\nx\n", &m, SearchOptions { stop_early: true, invert: false });
        assert_eq!(r.matches.len(), 1);
    }

    #[test]
    fn binary_input_is_flagged_not_searched() {
        let m = matcher("data");
        let r = search_bytes(b"data\x00more data", &m, defaults());
        assert!(r.binary);
        assert!(r.matches.is_empty());
    }

    #[test]
    fn crlf_endings_do_not_block_an_end_anchor() {
        let m = matcher("done$");
        let r = search_bytes(b"job done\r\nstill going\r\n", &m, defaults());
        assert_eq!(r.matches.len(), 1);
        assert_eq!(r.matches[0].line_number, 1);
    }

    #[test]
    fn empty_input_has_no_matches() {
        let m = matcher(".*");
        assert!(search_bytes(b"", &m, defaults()).matches.is_empty());
    }

    #[test]
    fn invert_returns_the_non_matching_lines() {
        let m = matcher("cat");
        let r = search_bytes(
            b"a dog\na cat\nthe cat sat\nbird\n",
            &m,
            SearchOptions { stop_early: false, invert: true },
        );
        assert_eq!(r.matches.len(), 2);
        assert_eq!(r.matches[0].line_number, 1);
        assert_eq!(r.matches[1].line_number, 4);
        // Inverted lines have nothing to highlight.
        assert!(r.matches[0].ranges.is_empty());
    }
}
