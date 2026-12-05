//! Names a repository by its origin remote (`owner/name`) or, without one, by its folder.

use std::fs;
use std::path::{Path, PathBuf};

/// The lowercase `owner/name` of the origin remote of the checkout at `path` (also a linked worktree or a folder
/// inside it), or the name of the folder when there is no usable remote.
#[must_use]
pub fn of(path: &Path) -> String {
    origin(path)
        .and_then(|url| normalize(&url))
        .unwrap_or_else(|| folder_name(path))
}

/// Whether `key` names the repository: its `owner/name` or only its name, ignoring case.
#[must_use]
pub fn matches(identity: &str, key: &str) -> bool {
    let (identity, key) = (identity.to_lowercase(), key.to_lowercase());
    identity == key || identity.rsplit('/').next() == Some(key.as_str())
}

fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().to_lowercase(),
    )
}

fn origin(path: &Path) -> Option<String> {
    let git = path
        .ancestors()
        .map(|folder| folder.join(".git"))
        .find(|git| git.exists())?;
    let config = if git.is_dir() {
        git
    } else {
        common_directory(&git)?
    }
    .join("config");
    remote_url(&fs::read_to_string(config).ok()?)
}

/// The shared Git directory of a linked worktree, whose `.git` is a file pointing to its own directory.
fn common_directory(git_file: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(git_file).ok()?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    let own = git_file.parent()?.join(target);
    Some(match fs::read_to_string(own.join("commondir")) {
        Ok(relative) => own.join(relative.trim()),
        Err(_) => own,
    })
}

fn remote_url(config: &str) -> Option<String> {
    let mut in_origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line == "[remote \"origin\"]";
        } else if in_origin
            && let Some(value) = line
                .strip_prefix("url")
                .and_then(|rest| rest.trim_start().strip_prefix('='))
        {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// `owner/name` of an HTTPS, SSH or `git@host:owner/name` remote; local paths are not a repository name.
fn normalize(url: &str) -> Option<String> {
    if !url.contains('@') && !url.contains("://") {
        return None;
    }
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let parts: Vec<&str> = url.split(['/', ':']).filter(|s| !s.is_empty()).collect();
    match parts.as_slice() {
        [.., owner, name] if parts.len() > 2 => Some(format!("{owner}/{name}").to_lowercase()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_remote_form_names_the_same_repository() {
        for url in [
            "git@github.com:Why-First/Agent-Feedback-MCP.git",
            "https://github.com/why-first/agent-feedback-mcp",
            "https://github.com/why-first/agent-feedback-mcp.git/",
            "ssh://git@github.com:22/why-first/agent-feedback-mcp.git",
        ] {
            assert_eq!(
                normalize(url).as_deref(),
                Some("why-first/agent-feedback-mcp"),
                "{url}"
            );
        }
        assert_eq!(normalize("/srv/git/project.git"), None);
    }

    #[test]
    fn a_key_names_the_repository_by_owner_and_name_or_by_name() {
        assert!(matches("why-first/why-mcp", "Why-First/Why-MCP"));
        assert!(matches("why-first/why-mcp", "why-mcp"));
        assert!(!matches("why-first/why-mcp", "first/why-mcp"));
        assert!(!matches("why-first/why-mcp", "why"));
    }
}
