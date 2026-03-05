// ── ramfs: In-memory filesystem for agenticOS ──
//
// A simple tree-structured filesystem stored entirely in RAM.
// Thread-safe via spin::Mutex, compatible with no_std + alloc.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// Metadata returned by `stat`.
pub struct FileStat {
    pub name: String,
    pub is_dir: bool,
    pub size: usize,
}

/// A node in the filesystem tree.
enum FsNode {
    File { content: String },
    Dir { children: BTreeMap<String, FsNode> },
}

impl FsNode {
    /// Create an empty directory node.
    fn new_dir() -> Self {
        FsNode::Dir {
            children: BTreeMap::new(),
        }
    }

    /// Create a file node with the given content.
    fn new_file(content: String) -> Self {
        FsNode::File { content }
    }

    fn is_dir(&self) -> bool {
        matches!(self, FsNode::Dir { .. })
    }

    /// Return the size: byte length for files, child count for directories.
    fn size(&self) -> usize {
        match self {
            FsNode::File { content } => content.len(),
            FsNode::Dir { children } => children.len(),
        }
    }
}

// ---------------------------------------------------------------------------
// Global state
// ---------------------------------------------------------------------------

/// The global filesystem instance, protected by a spinlock.
/// `None` before `init()` is called.
static FILESYSTEM: Mutex<Option<FsNode>> = Mutex::new(None);

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

/// Split a Unix-style absolute path into its components.
/// "/foo/bar.txt" -> ["foo", "bar.txt"]
/// "/"            -> [] (empty — refers to root itself)
fn split_path(path: &str) -> Result<Vec<&str>, &'static str> {
    if !path.starts_with('/') {
        return Err("path must be absolute (start with '/')");
    }

    let parts: Vec<&str> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    // Reject empty component names (e.g. "//foo" is fine after filter,
    // but individual names must not be empty after splitting).
    Ok(parts)
}

/// Walk the tree to find the node at `parts`, returning a shared reference.
fn resolve<'a>(root: &'a FsNode, parts: &[&str]) -> Result<&'a FsNode, &'static str> {
    let mut current = root;
    for &name in parts {
        match current {
            FsNode::Dir { children } => {
                current = children.get(name).ok_or("path not found")?;
            }
            FsNode::File { .. } => {
                return Err("not a directory in path");
            }
        }
    }
    Ok(current)
}

/// Walk the tree to find the node at `parts`, returning a mutable reference.
fn resolve_mut<'a>(root: &'a mut FsNode, parts: &[&str]) -> Result<&'a mut FsNode, &'static str> {
    let mut current = root;
    for &name in parts {
        match current {
            FsNode::Dir { children } => {
                current = children.get_mut(name).ok_or("path not found")?;
            }
            FsNode::File { .. } => {
                return Err("not a directory in path");
            }
        }
    }
    Ok(current)
}

/// Given an absolute path, split it into (parent_components, child_name).
/// Returns an error for the root path "/" since it has no parent in this sense.
fn split_parent_child(path: &str) -> Result<(Vec<&str>, &str), &'static str> {
    let parts = split_path(path)?;
    if parts.is_empty() {
        return Err("cannot operate on root directly");
    }
    let (parent, child) = parts.split_at(parts.len() - 1);
    Ok((parent.to_vec(), child[0]))
}

// ---------------------------------------------------------------------------
// Macro to reduce boilerplate: lock the mutex, get the root, or return error.
// ---------------------------------------------------------------------------

macro_rules! with_fs {
    ($guard:ident) => {
        let mut _lock = FILESYSTEM.lock();
        let $guard = match _lock.as_mut() {
            Some(root) => root,
            None => return Err("filesystem not initialised"),
        };
    };
}

macro_rules! with_fs_ref {
    ($guard:ident) => {
        let _lock = FILESYSTEM.lock();
        let $guard = match _lock.as_ref() {
            Some(root) => root,
            None => return Err("filesystem not initialised"),
        };
    };
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Initialise the filesystem with an empty root directory.
/// Safe to call multiple times — subsequent calls reset the filesystem.
pub fn init() {
    let mut fs = FILESYSTEM.lock();
    *fs = Some(FsNode::new_dir());
}

/// List the names of entries inside the directory at `path`.
pub fn list(path: &str) -> Result<Vec<String>, &'static str> {
    with_fs_ref!(root);

    let parts = split_path(path)?;
    let node = resolve(root, &parts)?;

    match node {
        FsNode::Dir { children } => {
            let names: Vec<String> = children.keys().cloned().collect();
            Ok(names)
        }
        FsNode::File { .. } => Err("not a directory"),
    }
}

/// Read the entire contents of the file at `path`.
pub fn read(path: &str) -> Result<String, &'static str> {
    with_fs_ref!(root);

    let parts = split_path(path)?;
    let node = resolve(root, &parts)?;

    match node {
        FsNode::File { content } => Ok(content.clone()),
        FsNode::Dir { .. } => Err("is a directory"),
    }
}

/// Write `data` to the file at `path`, creating or overwriting it.
/// The parent directory must already exist.
/// Returns the number of bytes written.
pub fn write(path: &str, data: &str) -> Result<usize, &'static str> {
    with_fs!(root);

    let (parent_parts, name) = split_parent_child(path)?;
    let parent = resolve_mut(root, &parent_parts)?;

    match parent {
        FsNode::Dir { children } => {
            let bytes = data.len();
            let content = String::from(data);

            // If the name already exists, it must be a file (not a dir).
            if let Some(existing) = children.get(name) {
                if existing.is_dir() {
                    return Err("cannot overwrite directory with file");
                }
            }

            children.insert(String::from(name), FsNode::new_file(content));
            Ok(bytes)
        }
        FsNode::File { .. } => Err("parent is not a directory"),
    }
}

/// Delete the file or **empty** directory at `path`.
pub fn delete(path: &str) -> Result<(), &'static str> {
    with_fs!(root);

    let (parent_parts, name) = split_parent_child(path)?;
    let parent = resolve_mut(root, &parent_parts)?;

    match parent {
        FsNode::Dir { children } => {
            // Check the target exists and, if it's a dir, that it's empty.
            match children.get(name) {
                None => return Err("path not found"),
                Some(FsNode::Dir { children: sub }) if !sub.is_empty() => {
                    return Err("directory not empty");
                }
                _ => {}
            }
            children.remove(name);
            Ok(())
        }
        FsNode::File { .. } => Err("parent is not a directory"),
    }
}

/// Create a directory at `path`. The parent must already exist.
pub fn mkdir(path: &str) -> Result<(), &'static str> {
    with_fs!(root);

    let (parent_parts, name) = split_parent_child(path)?;
    let parent = resolve_mut(root, &parent_parts)?;

    match parent {
        FsNode::Dir { children } => {
            if children.contains_key(name) {
                return Err("already exists");
            }
            children.insert(String::from(name), FsNode::new_dir());
            Ok(())
        }
        FsNode::File { .. } => Err("parent is not a directory"),
    }
}

/// Return metadata about the node at `path`.
pub fn stat(path: &str) -> Result<FileStat, &'static str> {
    with_fs_ref!(root);

    let parts = split_path(path)?;
    let node = resolve(root, &parts)?;

    // Derive the name: last component, or "/" for root.
    let name = parts
        .last()
        .map(|&s| String::from(s))
        .unwrap_or_else(|| String::from("/"));

    Ok(FileStat {
        name,
        is_dir: node.is_dir(),
        size: node.size(),
    })
}

/// Check whether a path exists (file or directory).
pub fn exists(path: &str) -> bool {
    let lock = FILESYSTEM.lock();
    let root = match lock.as_ref() {
        Some(r) => r,
        None => return false,
    };

    let parts = match split_path(path) {
        Ok(p) => p,
        Err(_) => return false,
    };

    resolve(root, &parts).is_ok()
}
