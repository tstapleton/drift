//! Reads the plain list files in the dotfiles repo, such as
//! `home-ignore.txt` and `macos/apps.txt`.

use std::io;
use std::path::Path;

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
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_lines(&dir.path().join("nope.txt")).unwrap(),
            Vec::<String>::new()
        );
    }
}
