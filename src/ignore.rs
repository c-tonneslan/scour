//! Parsing and matching of `.gitignore` files.
//!
//! This is a practical subset of git's ignore syntax: blank lines, `#`
//! comments, `!` negation, a trailing `/` for directory-only rules, leading
//! `/` for anchoring, and the `*` / `?` / `**` / `[...]` glob operators.
//! Each pattern is translated to a regex once and matched against paths
//! relative to the directory the `.gitignore` lives in.

use regex::Regex;

struct Rule {
    re: Regex,
    /// A `!`-prefixed rule re-includes a path an earlier rule excluded.
    negated: bool,
    /// A rule with a trailing `/` only applies to directories.
    dir_only: bool,
}

pub struct Gitignore {
    rules: Vec<Rule>,
}

impl Gitignore {
    pub fn parse(content: &str) -> Self {
        let mut rules = Vec::new();
        for raw in content.lines() {
            let line = raw.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (negated, rest) = match line.strip_prefix('!') {
                Some(r) => (true, r),
                None => (false, line),
            };
            let (dir_only, rest) = match rest.strip_suffix('/') {
                Some(r) => (true, r),
                None => (false, rest),
            };
            // A leading slash, or any interior slash, anchors the pattern to
            // the .gitignore's own directory. Otherwise it matches by base
            // name at any depth.
            let (anchored, rest) = match rest.strip_prefix('/') {
                Some(r) => (true, r),
                None => (rest.contains('/'), rest),
            };
            if rest.is_empty() {
                continue;
            }
            if let Ok(re) = Regex::new(&glob_to_regex(rest, anchored)) {
                rules.push(Rule {
                    re,
                    negated,
                    dir_only,
                });
            }
        }
        Self { rules }
    }

    /// The decision this file makes about `rel` (a path relative to the
    /// file's own directory, `/`-separated). `Some(true)` means ignore,
    /// `Some(false)` means a `!rule` re-included it, `None` means no rule
    /// here had an opinion. The last rule that matches wins.
    pub fn match_path(&self, rel: &str, is_dir: bool) -> Option<bool> {
        let mut decision = None;
        for rule in &self.rules {
            if rule.dir_only && !is_dir {
                continue;
            }
            if rule.re.is_match(rel) {
                decision = Some(!rule.negated);
            }
        }
        decision
    }

    /// Convenience wrapper used by the tests.
    #[cfg(test)]
    fn ignored(&self, rel: &str, is_dir: bool) -> bool {
        self.match_path(rel, is_dir) == Some(true)
    }
}

/// Translate one ignore glob into a regex matching a whole relative path.
/// When the rule isn't anchored the pattern may sit at any depth, and a
/// matched directory also matches everything beneath it.
fn glob_to_regex(glob: &str, anchored: bool) -> String {
    let mut re = String::from("^");
    if !anchored {
        re.push_str("(?:.*/)?");
    }
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '*' => {
                if chars.get(i + 1) == Some(&'*') {
                    // `**/` crosses any number of directories (including
                    // none); a bare `**` matches anything.
                    if chars.get(i + 2) == Some(&'/') {
                        re.push_str("(?:.*/)?");
                        i += 3;
                        continue;
                    }
                    re.push_str(".*");
                    i += 2;
                    continue;
                }
                // A single `*` stops at a directory separator.
                re.push_str("[^/]*");
            }
            '?' => re.push_str("[^/]"),
            '[' => {
                re.push('[');
                i += 1;
                if matches!(chars.get(i), Some('!') | Some('^')) {
                    re.push('^');
                    i += 1;
                }
                while i < chars.len() && chars[i] != ']' {
                    if chars[i] == '\\' {
                        re.push('\\');
                    }
                    re.push(chars[i]);
                    i += 1;
                }
                re.push(']');
            }
            '.' | '+' | '(' | ')' | '|' | '^' | '$' | '{' | '}' | '\\' => {
                re.push('\\');
                re.push(c);
            }
            _ => re.push(c),
        }
        i += 1;
    }
    re.push_str("(?:/.*)?$");
    re
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basename_pattern_matches_at_any_depth() {
        let gi = Gitignore::parse("*.log\n");
        assert!(gi.ignored("error.log", false));
        assert!(gi.ignored("src/error.log", false));
        assert!(gi.ignored("a/b/c/error.log", false));
        assert!(!gi.ignored("error.txt", false));
    }

    #[test]
    fn a_leading_slash_anchors_to_the_top_level() {
        let gi = Gitignore::parse("/build\n");
        assert!(gi.ignored("build", true));
        assert!(!gi.ignored("src/build", true));
    }

    #[test]
    fn an_interior_slash_anchors_too() {
        let gi = Gitignore::parse("src/generated\n");
        assert!(gi.ignored("src/generated", true));
        assert!(!gi.ignored("lib/src/generated", true));
    }

    #[test]
    fn a_trailing_slash_limits_the_rule_to_directories() {
        let gi = Gitignore::parse("cache/\n");
        assert!(gi.ignored("cache", true));
        assert!(!gi.ignored("cache", false));
    }

    #[test]
    fn a_directory_rule_matches_the_directory_itself() {
        // `node_modules/` ignores the directory; the walker then prunes it,
        // so the contents are never visited. A plain file named node_modules
        // is left alone, which is the whole point of the trailing slash.
        let gi = Gitignore::parse("node_modules/\n");
        assert!(gi.ignored("node_modules", true));
        assert!(!gi.ignored("node_modules", false));
    }

    #[test]
    fn a_plain_rule_also_matches_paths_beneath_it() {
        // Without a trailing slash the rule matches the directory and, when
        // queried directly, paths inside it too.
        let gi = Gitignore::parse("build\n");
        assert!(gi.ignored("build", true));
        assert!(gi.ignored("build/output.o", false));
    }

    #[test]
    fn negation_reincludes_a_path() {
        let gi = Gitignore::parse("*.log\n!keep.log\n");
        assert!(gi.ignored("error.log", false));
        assert!(!gi.ignored("keep.log", false));
    }

    #[test]
    fn double_star_crosses_directories() {
        let gi = Gitignore::parse("**/target\n");
        assert!(gi.ignored("target", true));
        assert!(gi.ignored("crates/foo/target", true));
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let gi = Gitignore::parse("# a comment\n\n*.tmp\n");
        assert_eq!(gi.rules.len(), 1);
        assert!(gi.ignored("x.tmp", false));
    }

    #[test]
    fn char_class_matches() {
        let gi = Gitignore::parse("foo.[oa]\n");
        assert!(gi.ignored("foo.o", false));
        assert!(gi.ignored("foo.a", false));
        assert!(!gi.ignored("foo.c", false));
    }

    #[test]
    fn question_mark_matches_one_non_separator() {
        let gi = Gitignore::parse("file?.txt\n");
        assert!(gi.ignored("file1.txt", false));
        assert!(!gi.ignored("file.txt", false));
        assert!(!gi.ignored("file12.txt", false));
    }
}
