# scour

A fast, parallel, gitignore-aware recursive grep, written in Rust.

`scour` walks a directory tree across every core you've got, matches each file
against a real regex engine, and skips whatever your `.gitignore` says to skip.
It's a from-scratch take on the ripgrep idea, deliberately kept small enough to
read in one sitting (about 900 lines across six files).

```
$ scour 'fn \w+\(' src/
src/walk.rs
40:pub fn walk<F>(roots: &[PathBuf], config: &WalkConfig, on_file: F)
96:fn process_dir<F>(

src/matcher.rs
30:    pub fn new(pattern: &str, opts: &MatchOptions) -> Result<Self, regex::Error> {
```

## Build

```
cargo build --release
```

The binary lands at `target/release/scour`. Rust 1.70 or newer.

## Usage

```
scour PATTERN [PATH...]
```

With no path it searches the current directory. With no path and something
piped in, it searches stdin instead:

```
scour 'TODO|FIXME' src/        # search a directory
scour -i error                 # case-insensitive, current directory
git diff | scour '^\+'         # search a stream
```

Useful flags:

| flag | what it does |
|------|--------------|
| `-i`, `--ignore-case` | case-insensitive |
| `-s`, `--case-sensitive` | force case-sensitive (overrides smart-case) |
| `-F`, `--fixed-strings` | treat the pattern as a literal, not a regex |
| `-w`, `--word-regexp` | only match on word boundaries |
| `-l`, `--files-with-matches` | print just the matching file paths |
| `-c`, `--count` | print a per-file count of matching lines |
| `-N`, `--no-line-number` | drop the line numbers |
| `--hidden` | search dotfiles and dot-directories too |
| `--no-ignore` | don't read `.gitignore` files |
| `-j`, `--threads N` | worker thread count (defaults to your core count) |
| `--color WHEN` | `auto` (default), `always`, or `never` |

Exit status follows grep: `0` if anything matched, `1` if nothing did, `2` on a
bad pattern or an unreadable path.

### Smart case

If you don't pass `-i` or `-s`, scour uses smart-case: a pattern typed entirely
in lowercase searches case-insensitively, and the moment you type a capital it
becomes case-sensitive. Escapes don't count, so `\D` won't flip a search to
sensitive.

## How it works

**The walk is the interesting part.** A pool of worker threads shares one queue
of directories. Each worker pops a directory, reads it, hands files to the
search code, and pushes any subdirectories back onto the queue. The tricky bit
is knowing when you're done: an atomic counter tracks how many directories are
still outstanding, incremented before a subdirectory is queued and decremented
after a directory is fully processed. Whichever worker drops the counter to zero
knows the whole tree is walked and sends a shutdown message to every worker.
That ordering (count up before you queue, count down after you finish) is what
keeps the counter from hitting zero while there's still work in flight.

**Gitignore** is parsed into a small regex per rule. Each pattern is translated
to a regex once (`*` becomes `[^/]*`, `**` crosses directory boundaries, `[...]`
stays a character class), and matched against paths relative to the directory
the `.gitignore` lives in. The walker keeps a stack of the `.gitignore` files
above the current directory; the deepest file with an opinion wins, so a nested
`!rule` can re-include something a parent excluded.

**Matching** runs on raw bytes via the `regex` crate's byte API, so a file that
isn't valid UTF-8 doesn't crash the search. Files with a NUL byte near the start
are treated as binary and skipped.

## What it doesn't do (yet)

Being honest about the edges, since this is a v1:

- No `-A`/`-B`/`-C` context lines.
- No glob include/exclude (`-g`) or file-type filters.
- It reads each file fully into memory rather than memory-mapping it. Fine for
  source trees; a memory-mapped reader would be the next step for huge files.
- Symlinks are not followed (which also means the walk can't get stuck in a
  cycle).
- `.gitignore` support is a practical subset, not every corner of git's spec.

## Tests

```
cargo test
```

The matcher, the gitignore translation, the line search, and the output
formatting each have their own unit tests.

## License

MIT
