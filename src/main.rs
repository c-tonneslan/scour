//! scour: a fast, parallel, gitignore-aware recursive grep.

mod ignore;
mod matcher;
mod output;
mod search;
mod walk;

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use clap::Parser;

use matcher::{CaseMode, MatchOptions, Matcher};
use output::{Mode, OutputOptions};
use search::SearchOptions;
use walk::WalkConfig;

#[derive(Parser)]
#[command(
    name = "scour",
    version,
    about = "A fast, parallel, gitignore-aware recursive grep"
)]
struct Args {
    /// Regex pattern to search for.
    pattern: String,

    /// Files or directories to search (default: the current directory).
    paths: Vec<String>,

    /// Case-insensitive search.
    #[arg(short = 'i', long = "ignore-case")]
    ignore_case: bool,

    /// Force a case-sensitive search, overriding smart-case.
    #[arg(short = 's', long = "case-sensitive", conflicts_with = "ignore_case")]
    case_sensitive: bool,

    /// Treat the pattern as a literal string rather than a regex.
    #[arg(short = 'F', long = "fixed-strings")]
    fixed_strings: bool,

    /// Only match the pattern on word boundaries.
    #[arg(short = 'w', long = "word-regexp")]
    word: bool,

    /// Invert the match: print lines that don't match the pattern.
    #[arg(short = 'v', long = "invert-match")]
    invert: bool,

    /// Print only the path of each file that contains a match.
    #[arg(short = 'l', long = "files-with-matches")]
    files_with_matches: bool,

    /// Print only a count of matching lines per file.
    #[arg(short = 'c', long = "count", conflicts_with = "files_with_matches")]
    count: bool,

    /// Don't print line numbers.
    #[arg(short = 'N', long = "no-line-number")]
    no_line_number: bool,

    /// Search hidden files and directories.
    #[arg(long = "hidden")]
    hidden: bool,

    /// Don't respect .gitignore files.
    #[arg(long = "no-ignore")]
    no_ignore: bool,

    /// Worker threads to use (default: the machine's parallelism).
    #[arg(short = 'j', long = "threads")]
    threads: Option<usize>,

    /// When to colorize output.
    #[arg(long = "color", value_enum, default_value_t = ColorWhen::Auto)]
    color: ColorWhen,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ColorWhen {
    Auto,
    Always,
    Never,
}

fn main() -> ExitCode {
    let args = Args::parse();

    let case = if args.ignore_case {
        CaseMode::Insensitive
    } else if args.case_sensitive {
        CaseMode::Sensitive
    } else {
        CaseMode::Smart
    };
    let matcher = match Matcher::new(
        &args.pattern,
        &MatchOptions {
            case,
            fixed_strings: args.fixed_strings,
            word: args.word,
        },
    ) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("scour: invalid pattern: {e}");
            return ExitCode::from(2);
        }
    };

    let mode = if args.files_with_matches {
        Mode::FilesWithMatches
    } else if args.count {
        Mode::Count
    } else {
        Mode::Normal
    };
    let color = match args.color {
        ColorWhen::Always => true,
        ColorWhen::Never => false,
        ColorWhen::Auto => io::stdout().is_terminal(),
    };
    let out_opts = OutputOptions {
        mode,
        line_numbers: !args.no_line_number,
        color,
    };
    // -l only needs to know whether a file matches, not every line.
    let search_opts = SearchOptions {
        stop_early: mode == Mode::FilesWithMatches,
        invert: args.invert,
    };

    let found = AtomicBool::new(false);

    // No paths given and stdin is piped in: search the stream, not the disk.
    if args.paths.is_empty() && !io::stdin().is_terminal() {
        match search::search_stdin(&matcher, search_opts) {
            Ok(result) if !result.binary => {
                let block = output::format_result(&PathBuf::from("<stdin>"), &result, &out_opts);
                if !block.is_empty() {
                    found.store(true, Ordering::Relaxed);
                    let _ = io::stdout().write_all(&block);
                }
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("scour: <stdin>: {e}");
                return ExitCode::from(2);
            }
        }
        return exit_code(found.load(Ordering::Relaxed));
    }

    let roots: Vec<PathBuf> = if args.paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        args.paths.iter().map(PathBuf::from).collect()
    };
    let config = WalkConfig {
        respect_gitignore: !args.no_ignore,
        include_hidden: args.hidden,
        threads: args
            .threads
            .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
            .unwrap_or(4),
    };

    let stdout = Mutex::new(io::stdout());
    walk::walk(&roots, &config, |path| {
        let result = match search::search_file(path, &matcher, search_opts) {
            Ok(result) => result,
            Err(e) => {
                eprintln!("scour: {}: {}", path.display(), e);
                return;
            }
        };
        if result.binary {
            return;
        }
        let block = output::format_result(path, &result, &out_opts);
        if block.is_empty() {
            return;
        }
        found.store(true, Ordering::Relaxed);
        let mut stdout = stdout.lock().unwrap();
        let _ = stdout.write_all(&block);
    });

    exit_code(found.load(Ordering::Relaxed))
}

/// grep's convention: exit 0 when something matched, 1 when nothing did.
fn exit_code(found: bool) -> ExitCode {
    if found {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
