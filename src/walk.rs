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
