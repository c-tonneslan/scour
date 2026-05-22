//! Formats search results for the terminal.
//!
//! Output is built as raw bytes so a line that isn't valid UTF-8 still
//! prints through unchanged.

use std::path::Path;

use crate::search::{FileResult, LineMatch};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// File header followed by `line_number:line` for each match.
    Normal,
    /// Just the path of each file that had a match (`-l`).
    FilesWithMatches,
    /// `path:count` for each file that had a match (`-c`).
    Count,
}

pub struct OutputOptions {
    pub mode: Mode,
    pub line_numbers: bool,
    pub color: bool,
}

const RESET: &[u8] = b"\x1b[0m";
const PATH_COLOR: &[u8] = b"\x1b[35m"; // magenta
const LINE_COLOR: &[u8] = b"\x1b[32m"; // green
const MATCH_COLOR: &[u8] = b"\x1b[1;31m"; // bold red

/// Render one file's result. Returns empty bytes when there's nothing to
/// show, so the caller can skip files with no matches.
pub fn format_result(path: &Path, result: &FileResult, opts: &OutputOptions) -> Vec<u8> {
    let mut out = Vec::new();
    if result.matches.is_empty() {
        return out;
    }
    match opts.mode {
        Mode::FilesWithMatches => {
            write_path(&mut out, path, opts);
            out.push(b'\n');
        }
        Mode::Count => {
            write_path(&mut out, path, opts);
            out.extend_from_slice(format!(":{}\n", result.matches.len()).as_bytes());
        }
        Mode::Normal => {
            write_path(&mut out, path, opts);
            out.push(b'\n');
            for m in &result.matches {
                write_match_line(&mut out, m, opts);
            }
            out.push(b'\n');
        }
    }
    out
}

fn write_path(out: &mut Vec<u8>, path: &Path, opts: &OutputOptions) {
    let display = path.to_string_lossy();
    if opts.color {
        out.extend_from_slice(PATH_COLOR);
        out.extend_from_slice(display.as_bytes());
        out.extend_from_slice(RESET);
    } else {
        out.extend_from_slice(display.as_bytes());
    }
}

fn write_match_line(out: &mut Vec<u8>, m: &LineMatch, opts: &OutputOptions) {
    if opts.line_numbers {
        if opts.color {
            out.extend_from_slice(LINE_COLOR);
            out.extend_from_slice(m.line_number.to_string().as_bytes());
            out.extend_from_slice(RESET);
        } else {
            out.extend_from_slice(m.line_number.to_string().as_bytes());
        }
        out.push(b':');
    }
    write_highlighted(out, &m.text, &m.ranges, opts);
    out.push(b'\n');
}

fn write_highlighted(
    out: &mut Vec<u8>,
    text: &[u8],
    ranges: &[(usize, usize)],
    opts: &OutputOptions,
) {
    if !opts.color || ranges.is_empty() {
        out.extend_from_slice(text);
        return;
    }
    let mut pos = 0;
    for &(start, end) in ranges {
        let start = start.min(text.len());
        let end = end.min(text.len());
        if start < pos {
            continue;
        }
        out.extend_from_slice(&text[pos..start]);
        out.extend_from_slice(MATCH_COLOR);
        out.extend_from_slice(&text[start..end]);
        out.extend_from_slice(RESET);
        pos = end;
    }
    out.extend_from_slice(&text[pos..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(lines: &[(u64, &str, Vec<(usize, usize)>)]) -> FileResult {
        FileResult {
            matches: lines
                .iter()
                .map(|(n, t, r)| LineMatch {
                    line_number: *n,
                    text: t.as_bytes().to_vec(),
                    ranges: r.clone(),
                })
                .collect(),
            binary: false,
        }
    }

    #[test]
    fn normal_mode_prints_a_header_then_numbered_lines() {
        let r = result(&[(2, "a cat", vec![(2, 5)]), (4, "cat nap", vec![(0, 3)])]);
        let opts = OutputOptions {
            mode: Mode::Normal,
            line_numbers: true,
            color: false,
        };
        let out = String::from_utf8(format_result(Path::new("pets.txt"), &r, &opts)).unwrap();
        assert_eq!(out, "pets.txt\n2:a cat\n4:cat nap\n\n");
    }

    #[test]
    fn count_mode_prints_path_and_count() {
        let r = result(&[(1, "x", vec![(0, 1)]), (2, "x", vec![(0, 1)])]);
        let opts = OutputOptions {
            mode: Mode::Count,
            line_numbers: true,
            color: false,
        };
        let out = String::from_utf8(format_result(Path::new("f"), &r, &opts)).unwrap();
        assert_eq!(out, "f:2\n");
    }

    #[test]
    fn files_with_matches_mode_prints_only_the_path() {
        let r = result(&[(1, "x", vec![(0, 1)])]);
        let opts = OutputOptions {
            mode: Mode::FilesWithMatches,
            line_numbers: false,
            color: false,
        };
        let out = String::from_utf8(format_result(Path::new("f"), &r, &opts)).unwrap();
        assert_eq!(out, "f\n");
    }

    #[test]
    fn a_file_with_no_matches_renders_nothing() {
        let r = result(&[]);
        let opts = OutputOptions {
            mode: Mode::Normal,
            line_numbers: true,
            color: false,
        };
        assert!(format_result(Path::new("f"), &r, &opts).is_empty());
    }

    #[test]
    fn color_wraps_matched_spans_only() {
        let r = result(&[(1, "a cat b", vec![(2, 5)])]);
        let opts = OutputOptions {
            mode: Mode::Normal,
            line_numbers: false,
            color: true,
        };
        let out = String::from_utf8(format_result(Path::new("f"), &r, &opts)).unwrap();
        assert!(out.contains("a \x1b[1;31mcat\x1b[0m b"));
    }
}
