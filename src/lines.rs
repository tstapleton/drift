//! Reads line-based list files: drift's ignore files (`home.ignore`,
//! `apps.ignore`) and the Brewfile's `mas` lines.

use std::io;
use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// An ignore file couldn't be used.
#[derive(Debug, thiserror::Error)]
pub enum IgnoreFileError {
    #[error("could not read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("invalid glob {pattern:?} in {}", path.display())]
    Glob {
        path: PathBuf,
        pattern: String,
        #[source]
        source: globset::Error,
    },
}

/// The globs in an ignore file, one per line, `#` starting a comment. `*`
/// and `?` stay within one path segment; `**` crosses segments. A missing
/// file ignores nothing.
///
/// # Errors
///
/// Fails when the file exists but can't be read, or a glob is invalid.
pub fn read_globs(path: &Path) -> Result<GlobSet, IgnoreFileError> {
    let patterns = read_lines(path).map_err(|source| IgnoreFileError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let glob_error = |pattern: &str, source| IgnoreFileError::Glob {
        path: path.to_path_buf(),
        pattern: pattern.to_owned(),
        source,
    };
    let mut builder = GlobSetBuilder::new();
    for pattern in &patterns {
        let glob = GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .map_err(|source| glob_error(pattern, source))?;
        builder.add(glob);
    }
    builder.build().map_err(|source| glob_error("", source))
}

/// A list file's lines, without `#` comments, surrounding space, or blank
/// lines. A missing file is an empty list.
///
/// # Errors
///
/// Fails when the file exists but can't be read as UTF-8 text.
pub fn read_lines(path: &Path) -> io::Result<Vec<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(lines(&text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

/// `text`'s lines, without `#` comments, surrounding space, or blank lines.
#[must_use]
pub fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| {
            line.split_once('#')
                .map_or(line, |(before, _)| before)
                .trim()
        })
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_comments_space_and_blank_lines() {
        let text = "# heading\n\n  .cache  \n.zsh_history # history\n\t\n.npm\n";
        assert_eq!(lines(text), [".cache", ".zsh_history", ".npm"]);
    }

    #[test]
    fn globs_stay_within_a_segment_unless_double_star() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.ignore");
        std::fs::write(
            &path,
            "# comment\n.codex/*.json\n**/.DS_Store\nFestivitas.app  # https://festivitas.app/\n",
        )
        .unwrap();

        let globs = read_globs(&path).unwrap();

        assert!(globs.is_match(".codex/auth.json"));
        assert!(!globs.is_match(".codex/sub/auth.json"));
        assert!(globs.is_match(".DS_Store"));
        assert!(globs.is_match("a/b/.DS_Store"));
        assert!(globs.is_match("Festivitas.app"));
        assert!(read_globs(&dir.path().join("missing")).unwrap().is_empty());
    }

    #[test]
    fn an_invalid_glob_is_an_error_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.ignore");
        std::fs::write(&path, ".cache\n[oops\n").unwrap();

        let err = read_globs(&path).unwrap_err();

        assert!(
            err.to_string().starts_with("invalid glob \"[oops\""),
            "{err}"
        );
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_lines(&dir.path().join("nope.txt")).unwrap(),
            Vec::<String>::new()
        );
    }
}
