//! Narrowing `drift repos` to an owner, a repo name, or `owner/repo`.

/// One filter argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pattern {
    /// `owner/repo`: exactly that repo.
    OwnerRepo { owner: String, repo: String },
    /// A bare word: every repo of that owner, and every repo with that name.
    Name(String),
}

impl std::fmt::Display for Pattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OwnerRepo { owner, repo } => write!(f, "{owner}/{repo}"),
            Self::Name(word) => write!(f, "{word}"),
        }
    }
}

/// A filter argument that can't be a pattern.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("invalid filter {0:?}: expected an owner, a repo name, or owner/repo")]
pub struct InvalidPattern(pub String);

impl Pattern {
    /// Parses one filter argument.
    ///
    /// # Errors
    ///
    /// Fails on an empty argument, an empty side of `/`, or more than one
    /// `/`.
    pub fn parse(text: &str) -> Result<Self, InvalidPattern> {
        let invalid = || InvalidPattern(text.to_owned());
        match text.split('/').collect::<Vec<_>>().as_slice() {
            [word] if !word.is_empty() => Ok(Self::Name((*word).to_owned())),
            [owner, repo] if !owner.is_empty() && !repo.is_empty() => Ok(Self::OwnerRepo {
                owner: (*owner).to_owned(),
                repo: (*repo).to_owned(),
            }),
            _ => Err(invalid()),
        }
    }

    /// Whether this pattern selects the repo `owner/name`.
    #[must_use]
    pub fn matches(&self, owner: &str, name: &str) -> bool {
        match self {
            Self::OwnerRepo {
                owner: want_owner,
                repo,
            } => owner == want_owner && name == repo,
            Self::Name(word) => owner == word || name == word,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(n: &str) -> Pattern {
        Pattern::Name(n.into())
    }

    #[test]
    fn parse_word_and_owner_repo() {
        assert_eq!(Pattern::parse("tstapleton"), Ok(name("tstapleton")));
        assert_eq!(
            Pattern::parse("tstapleton/dotfiles"),
            Ok(Pattern::OwnerRepo {
                owner: "tstapleton".into(),
                repo: "dotfiles".into()
            })
        );
    }

    #[test]
    fn parse_rejects_malformed() {
        for text in ["", "/", "a/", "/b", "a/b/c"] {
            assert_eq!(
                Pattern::parse(text),
                Err(InvalidPattern(text.into())),
                "{text:?}"
            );
        }
    }

    #[test]
    fn word_matches_owner_or_repo_name() {
        let p = name("dotfiles");
        assert!(p.matches("tstapleton", "dotfiles"));
        assert!(p.matches("someone", "dotfiles"));
        assert!(p.matches("dotfiles", "anything"));
        assert!(!p.matches("tstapleton", "notes"));
        // Exact, not substring or case-insensitive.
        assert!(!p.matches("tstapleton", "dotfiles-old"));
        assert!(!p.matches("tstapleton", "Dotfiles"));
    }

    #[test]
    fn owner_repo_matches_only_that_repo() {
        let p = Pattern::parse("tstapleton/dotfiles").unwrap();
        assert!(p.matches("tstapleton", "dotfiles"));
        assert!(!p.matches("someone", "dotfiles"));
        assert!(!p.matches("tstapleton", "notes"));
    }
}
