//! File-system helpers shared by the `dotfiles` check and `adopt`. They
//! read only.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// A path couldn't be read.
#[derive(Debug, thiserror::Error)]
#[error("could not read {}", path.display())]
pub struct ReadError {
    pub path: PathBuf,
    #[source]
    pub source: io::Error,
}

impl ReadError {
    fn at(path: &Path) -> impl FnOnce(io::Error) -> Self + '_ {
        move |source| Self {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// What's at a path, without following a symlink at the end of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Missing,
    File,
    Dir,
    Symlink,
}

pub(crate) fn kind_of(path: &Path) -> Result<Kind, ReadError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => Ok(Kind::Symlink),
        Ok(meta) if meta.is_dir() => Ok(Kind::Dir),
        // Anything else that exists (sockets, fifos) counts as a file.
        Ok(_) => Ok(Kind::File),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(Kind::Missing)
        }
        Err(source) => Err(ReadError::at(path)(source)),
    }
}

/// Names in a folder, sorted.
pub(crate) fn list(dir: &Path) -> Result<Vec<OsString>, ReadError> {
    let mut names = std::fs::read_dir(dir)
        .map_err(ReadError::at(dir))?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(ReadError::at(dir))?;
    names.sort();
    Ok(names)
}

/// Where a symlink points, made absolute against the link's folder.
pub(crate) fn link_target(link: &Path) -> Result<PathBuf, ReadError> {
    let target = std::fs::read_link(link).map_err(ReadError::at(link))?;
    Ok(match link.parent() {
        Some(parent) if target.is_relative() => parent.join(target),
        _ => target,
    })
}

/// True when the symlink at `link` leads to `expected`, compared as written
/// or after resolving both (for `..` and symlinked folders such as
/// `/tmp`).
pub(crate) fn points_to(link: &Path, expected: &Path) -> Result<bool, ReadError> {
    if link_target(link)? == expected {
        return Ok(true);
    }
    Ok(match (link.canonicalize(), expected.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    })
}

/// True when the symlink at `link` leads somewhere inside `dir`.
pub(crate) fn points_into(link: &Path, dir: &Path) -> Result<bool, ReadError> {
    if link_target(link)?.starts_with(dir) {
        return Ok(true);
    }
    Ok(match (link.canonicalize(), dir.canonicalize()) {
        (Ok(a), Ok(b)) => a.starts_with(b),
        _ => false,
    })
}

/// `path` resolved, following every symlink.
pub(crate) fn canonical(path: &Path) -> Result<PathBuf, ReadError> {
    path.canonicalize().map_err(ReadError::at(path))
}

/// `path` with `home` written as `~`.
pub(crate) fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
