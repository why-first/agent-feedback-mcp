//! Names a repository by the host and path of its remote or, without one, by its folder.

use std::fs;
use std::path::{Path, PathBuf};

/// A repository: the host and the full path of its remote, both lowercase. The host is empty when it is not known:
/// for a checkout without a usable remote, whose path is the folder name, and for a record written before hosts
/// were stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Identity {
    pub host: String,
    pub path: String,
}

impl Identity {
    #[must_use]
    pub fn new(host: &str, path: &str) -> Identity {
        Identity {
            host: host.to_lowercase(),
            path: path.to_lowercase(),
        }
    }

    /// `host/path`, or the path alone when the host is not known.
    #[must_use]
    pub fn qualified(&self) -> String {
        if self.host.is_empty() {
            self.path.clone()
        } else {
            format!("{}/{}", self.host, self.path)
        }
    }

    /// The host, when it is known.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        (!self.host.is_empty()).then_some(self.host.as_str())
    }

    /// Whether a record without a host may be this repository: it was named by the last two segments of the path.
    #[must_use]
    pub fn continues(&self, hostless: &Identity) -> bool {
        !self.host.is_empty()
            && hostless.host.is_empty()
            && hostless.path.contains('/')
            && matches(&self.path, &hostless.path)
    }
}

/// The repository of the checkout at `path` (also a linked worktree or a folder inside it): the host and path of
/// its origin remote, or of its only remote when none is called origin, else the name of the folder.
#[must_use]
pub fn of(path: &Path) -> Identity {
    remote(path)
        .and_then(|url| normalize(&url))
        .unwrap_or_else(|| Identity::new("", &folder_name(path)))
}

/// Whether `key` names the repository `qualified`: its trailing path segments, up to all of them with the host,
/// ignoring case.
#[must_use]
pub fn matches(qualified: &str, key: &str) -> bool {
    let (qualified, key) = (qualified.to_lowercase(), key.to_lowercase());
    !key.is_empty()
        && qualified
            .strip_suffix(key.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
}

/// How much of a repository a key names: the number of its segments.
#[must_use]
pub fn specificity(key: &str) -> usize {
    key.split('/').count()
}

fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().to_lowercase(),
    )
}

fn remote(path: &Path) -> Option<String> {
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
    let mut remotes: Vec<(&str, String)> = Vec::new();
    let mut current = None;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            current = line
                .strip_prefix("[remote \"")
                .and_then(|rest| rest.strip_suffix("\"]"));
        } else if let Some(name) = current
            && let Some(value) = line
                .strip_prefix("url")
                .and_then(|rest| rest.trim_start().strip_prefix('='))
            && remotes.iter().all(|(known, _)| *known != name)
        {
            remotes.push((name, value.trim().to_string()));
        }
    }
    match remotes.iter().position(|(name, _)| *name == "origin") {
        Some(origin) => Some(remotes.swap_remove(origin).1),
        None if remotes.len() == 1 => remotes.pop().map(|(_, url)| url),
        None => None,
    }
}

/// The host and path of an HTTPS, SSH or `git@host:owner/name` remote, without user, port and `.git`; local paths
/// and paths of a single segment are not a repository name.
fn normalize(url: &str) -> Option<Identity> {
    let (authority, path) = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None if url.contains('@') => url.split_once(':')?,
        None => return None,
    };
    let host = authority.rsplit('@').next()?;
    let host = match host.strip_prefix('[') {
        Some(_) => &host[..=host.find(']')?],
        None => host.split(':').next()?,
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if host.is_empty() || segments.len() < 2 {
        return None;
    }
    Some(Identity::new(host, &segments.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_remote_form_names_the_same_repository() {
        for url in [
            "git@github.com:Why-First/Agent-Feedback-MCP.git",
            "https://github.com/why-first/agent-feedback-mcp",
            "https://user@GitHub.com/why-first/agent-feedback-mcp.git/",
            "ssh://git@github.com:22/why-first/agent-feedback-mcp.git",
        ] {
            assert_eq!(
                normalize(url),
                Some(Identity::new("github.com", "why-first/agent-feedback-mcp")),
                "{url}"
            );
        }
        for url in [
            "/srv/git/project.git",
            "file:///srv/git/project.git",
            "git@host:project.git",
        ] {
            assert_eq!(normalize(url), None, "{url}");
        }
    }

    #[test]
    fn the_host_and_every_group_of_the_path_are_kept() {
        for url in [
            "git@gitlab.example:Group/Subgroup/Name.git",
            "https://gitlab.example:8443/group/subgroup/name.git",
        ] {
            assert_eq!(
                normalize(url),
                Some(Identity::new("gitlab.example", "group/subgroup/name")),
                "{url}"
            );
        }
        assert_eq!(
            normalize("ssh://git@[2001:db8::1]:2222/group/name.git"),
            Some(Identity::new("[2001:db8::1]", "group/name"))
        );
    }

    #[test]
    fn origin_is_the_remote_and_else_the_only_one() {
        let origin = "[remote \"fork\"]\n\turl = a\n[remote \"origin\"]\n\turl = b\n";
        assert_eq!(remote_url(origin).as_deref(), Some("b"));
        let only = "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = a\n\tfetch = x\n";
        assert_eq!(remote_url(only).as_deref(), Some("a"));
        let several = "[remote \"one\"]\n\turl = a\n[remote \"two\"]\n\turl = b\n";
        assert_eq!(remote_url(several), None);
        assert_eq!(remote_url("[core]\n\tbare = false\n"), None);
    }

    #[test]
    fn a_key_names_the_repository_by_trailing_segments() {
        let qualified = "gitlab.example/group/subgroup/name";
        for key in [
            "Name",
            "subgroup/name",
            "group/subgroup/name",
            "GitLab.example/group/subgroup/name",
        ] {
            assert!(matches(qualified, key), "{key}");
        }
        for key in ["group/name", "roup/subgroup/name", "ame", "subgroup", ""] {
            assert!(!matches(qualified, key), "{key}");
        }
    }

    #[test]
    fn a_record_without_a_host_may_continue_as_the_repository_its_name_ends() {
        let nested = Identity::new("gitlab.example", "group/subgroup/name");
        assert!(nested.continues(&Identity::new("", "subgroup/name")));
        assert!(!nested.continues(&Identity::new("", "name")));
        assert!(!nested.continues(&Identity::new("", "other/name")));
        assert!(!nested.continues(&Identity::new("github.com", "subgroup/name")));
    }
}
