//! Parallel recursive directory walk.
//!
//! A pool of worker threads shares one work queue of directories. Each
//! worker reads a directory, hands files to a callback, and pushes any
//! subdirectories back onto the queue. An atomic counter tracks how many
//! directories are still outstanding; when it hits zero the worker that
//! observed it wakes the rest to shut down.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

use crossbeam_channel::{unbounded, Sender};

use crate::ignore::Gitignore;

pub struct WalkConfig {
    pub respect_gitignore: bool,
    pub include_hidden: bool,
    pub threads: usize,
}

/// A directory's worth of `.gitignore` files, each paired with the directory
/// it was found in so paths can be made relative to it.
type IgnoreStack = Arc<Vec<(PathBuf, Arc<Gitignore>)>>;

enum Job {
    Dir { path: PathBuf, ignores: IgnoreStack },
    Quit,
}

/// Walk `roots` in parallel, calling `on_file` for every file that is not
/// hidden or ignored. The callback runs on worker threads, so it must be
/// `Send + Sync`. A root that is itself a file is passed straight through.
pub fn walk<F>(roots: &[PathBuf], config: &WalkConfig, on_file: F)
where
    F: Fn(&Path) + Send + Sync,
{
    let (tx, rx) = unbounded::<Job>();
    let pending = AtomicUsize::new(0);
    let threads = config.threads.max(1);
    let empty: IgnoreStack = Arc::new(Vec::new());

    for root in roots {
        match fs::metadata(root) {
            Ok(m) if m.is_dir() => {
                pending.fetch_add(1, Ordering::SeqCst);
                let _ = tx.send(Job::Dir {
                    path: root.clone(),
                    ignores: empty.clone(),
                });
            }
            Ok(_) => on_file(root),
            Err(e) => eprintln!("scour: {}: {}", root.display(), e),
        }
    }
    if pending.load(Ordering::SeqCst) == 0 {
        return;
    }

    thread::scope(|scope| {
        for _ in 0..threads {
            let rx = rx.clone();
            let tx = tx.clone();
            let pending = &pending;
            let on_file = &on_file;
            scope.spawn(move || {
                while let Ok(job) = rx.recv() {
                    let (path, ignores) = match job {
                        Job::Dir { path, ignores } => (path, ignores),
                        Job::Quit => break,
                    };
                    process_dir(&path, &ignores, config, &tx, pending, on_file);
                    if pending.fetch_sub(1, Ordering::SeqCst) == 1 {
                        // The queue is empty and nothing else is in flight.
                        // Send one Quit per worker so they all wake and exit.
                        for _ in 0..threads {
                            let _ = tx.send(Job::Quit);
                        }
                    }
                }
            });
        }
    });
}

fn process_dir<F>(
    dir: &Path,
    parent_ignores: &IgnoreStack,
    config: &WalkConfig,
    tx: &Sender<Job>,
    pending: &AtomicUsize,
    on_file: &F,
) where
    F: Fn(&Path),
{
    // Extend the ignore stack with this directory's own .gitignore, if any.
    let ignores: IgnoreStack = if config.respect_gitignore {
        match fs::read_to_string(dir.join(".gitignore")) {
            Ok(content) => {
                let mut stack = parent_ignores.as_ref().clone();
                stack.push((dir.to_path_buf(), Arc::new(Gitignore::parse(&content))));
                Arc::new(stack)
            }
            Err(_) => Arc::clone(parent_ignores),
        }
    } else {
        Arc::clone(parent_ignores)
    };

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("scour: {}: {}", dir.display(), e);
            return;
        }
    };

    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        // Symlinks are left alone: not followed, so the walk can't cycle.
        let is_dir = file_type.is_dir();
        if !is_dir && !file_type.is_file() {
            continue;
        }

        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_dir && name == ".git" {
            continue;
        }
        if !config.include_hidden && name.starts_with('.') {
            continue;
        }

        let path = entry.path();
        if config.respect_gitignore && is_ignored(&path, is_dir, &ignores) {
            continue;
        }

        if is_dir {
            pending.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(Job::Dir {
                path,
                ignores: Arc::clone(&ignores),
            });
        } else {
            on_file(&path);
        }
    }
}

/// Consult every `.gitignore` on the stack, shallowest first. The deepest
/// file that has an opinion wins, so a nested file can re-include a path.
fn is_ignored(path: &Path, is_dir: bool, stack: &[(PathBuf, Arc<Gitignore>)]) -> bool {
    let mut decision = None;
    for (base, gi) in stack {
        if let Ok(rel) = path.strip_prefix(base) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if let Some(d) = gi.match_path(&rel, is_dir) {
                decision = Some(d);
            }
        }
    }
    decision == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::fs;
    use std::sync::Mutex;

    use tempfile::TempDir;

    fn write(p: &Path, content: &str) {
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, content).unwrap();
    }

    /// Walk `root` with the given config and return every file path the
    /// callback saw, made relative to `root` and normalized to forward
    /// slashes so the assertions are platform-independent.
    fn walk_collect(root: &Path, config: &WalkConfig) -> HashSet<String> {
        let seen = Mutex::new(HashSet::new());
        walk(&[root.to_path_buf()], config, |p| {
            let rel = p.strip_prefix(root).unwrap_or(p);
            let s = rel.to_string_lossy().replace('\\', "/");
            seen.lock().unwrap().insert(s);
        });
        seen.into_inner().unwrap()
    }

    fn default_config() -> WalkConfig {
        WalkConfig {
            respect_gitignore: true,
            include_hidden: false,
            threads: 2,
        }
    }

    #[test]
    fn walks_files_at_any_depth() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join("a.txt"), "");
        write(&root.join("sub/b.txt"), "");
        write(&root.join("sub/deep/c.txt"), "");

        let got = walk_collect(root, &default_config());
        assert_eq!(
            got,
            HashSet::from([
                "a.txt".to_string(),
                "sub/b.txt".to_string(),
                "sub/deep/c.txt".to_string(),
            ])
        );
    }

    #[test]
    fn gitignore_excludes_matching_files() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join(".gitignore"), "*.log\n");
        write(&root.join("keep.txt"), "");
        write(&root.join("drop.log"), "");

        let got = walk_collect(root, &default_config());
        assert!(got.contains("keep.txt"));
        assert!(!got.contains("drop.log"));
    }

    #[test]
    fn nested_negation_re_includes_a_parent_excluded_path() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join(".gitignore"), "*.log\n");
        write(&root.join("sub/.gitignore"), "!keep.log\n");
        write(&root.join("top.log"), "");
        write(&root.join("sub/keep.log"), "");

        let got = walk_collect(root, &default_config());
        assert!(!got.contains("top.log"));
        assert!(got.contains("sub/keep.log"));
    }

    #[test]
    fn hidden_files_are_skipped_by_default() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join(".secret.txt"), "");
        write(&root.join("visible.txt"), "");
        write(&root.join(".hidden_dir/inside.txt"), "");

        let got = walk_collect(root, &default_config());
        assert_eq!(got, HashSet::from(["visible.txt".to_string()]));
    }

    #[test]
    fn include_hidden_walks_dotfiles_and_dot_directories() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join(".secret.txt"), "");
        write(&root.join(".hidden_dir/inside.txt"), "");

        let got = walk_collect(
            root,
            &WalkConfig {
                respect_gitignore: true,
                include_hidden: true,
                threads: 2,
            },
        );
        assert!(got.contains(".secret.txt"));
        assert!(got.contains(".hidden_dir/inside.txt"));
    }

    #[test]
    fn dot_git_directory_is_skipped_even_with_include_hidden() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join(".git/HEAD"), "");
        write(&root.join("main.rs"), "");

        let got = walk_collect(
            root,
            &WalkConfig {
                respect_gitignore: true,
                include_hidden: true,
                threads: 2,
            },
        );
        assert!(got.contains("main.rs"));
        assert!(!got.iter().any(|s| s.starts_with(".git/")));
    }

    #[test]
    fn no_ignore_walks_gitignored_files() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(&root.join(".gitignore"), "*.log\n");
        write(&root.join("drop.log"), "");

        let got = walk_collect(
            root,
            &WalkConfig {
                respect_gitignore: false,
                include_hidden: false,
                threads: 2,
            },
        );
        assert!(got.contains("drop.log"));
    }

    #[test]
    fn single_file_root_is_passed_through() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("only.txt");
        write(&file, "");

        let seen = Mutex::new(Vec::new());
        walk(&[file.clone()], &default_config(), |p| {
            seen.lock().unwrap().push(p.to_path_buf());
        });
        let seen = seen.into_inner().unwrap();
        assert_eq!(seen, vec![file]);
    }

    #[test]
    fn unreadable_root_does_not_crash() {
        // A path that just isn't there. The walker should print to stderr
        // (we ignore stderr here) and return cleanly.
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does_not_exist");
        walk(&[missing], &default_config(), |_| {
            panic!("callback should not fire for a missing root");
        });
    }
}
