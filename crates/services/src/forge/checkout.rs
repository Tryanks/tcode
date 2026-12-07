use super::Repository;
use std::cell::OnceCell;
use std::path::Path;

pub struct Checkout<'a> {
    cwd: &'a Path,
    remotes: OnceCell<Vec<(String, String)>>,
}

impl<'a> Checkout<'a> {
    pub fn new(cwd: &'a Path) -> Self {
        Self {
            cwd,
            remotes: OnceCell::new(),
        }
    }

    pub(crate) fn cwd(&self) -> &Path {
        self.cwd
    }

    pub(crate) fn remotes(&self) -> &[(String, String)] {
        self.remotes.get_or_init(|| {
            git(self.cwd, &["remote", "-v"])
                .unwrap_or_default()
                .lines()
                .filter_map(|line| {
                    let mut parts = line.split_whitespace();
                    let name = parts.next()?;
                    let url = parts.next()?;
                    (parts.next()? == "(fetch)").then(|| (name.to_owned(), url.to_owned()))
                })
                .collect()
        })
    }
}

fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    crate::github::repository::git_read(cwd, args)
}

pub(crate) fn remotes<T>(
    checkout: &Checkout<'_>,
    remote: impl Fn(&str) -> Option<T>,
) -> Vec<(String, T)> {
    checkout
        .remotes()
        .iter()
        .filter_map(|(name, url)| Some((name.clone(), remote(url)?)))
        .collect()
}

pub(crate) fn resolve(
    checkout: &Checkout<'_>,
    remote: impl Fn(&str) -> Option<Repository>,
) -> Option<Repository> {
    let remotes = remotes(checkout, remote);
    ["upstream", "origin"]
        .iter()
        .find_map(|name| remotes.iter().find(|(remote, _)| remote == name))
        .or_else(|| remotes.first())
        .map(|(_, repository)| repository.clone())
}

pub(crate) fn component(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub(crate) fn strip_http_scheme(value: &str) -> Option<&str> {
    value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
}

pub(crate) fn pr_number(value: &str) -> Option<u64> {
    value.parse().ok().filter(|number| *number > 0)
}

pub(crate) fn web_url_parts(rest: &str) -> Option<(&str, Vec<&str>)> {
    let mut parts = rest.split('/');
    Some((parts.next()?, parts.collect()))
}

pub(crate) fn selector_parts(value: &str) -> Vec<&str> {
    let value = value.trim().trim_end_matches('/');
    let value = strip_http_scheme(value).unwrap_or(value);
    value.split('/').collect()
}

pub(crate) fn web_url_rest(value: &str) -> Option<String> {
    let value = value.trim().split(['?', '#']).next()?;
    strip_http_scheme(value).map(str::to_ascii_lowercase)
}

pub(crate) enum RemoteLocation<'a> {
    Http {
        host_port: String,
        path: Vec<&'a str>,
    },
    Ssh {
        host: String,
        path: Vec<&'a str>,
    },
}

pub(crate) fn parse_remote(value: &str) -> Option<RemoteLocation<'_>> {
    let value = value.trim();
    if let Some(rest) = strip_http_scheme(value) {
        let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
        let mut parts = rest.split('/');
        let host_port = parts.next()?.to_ascii_lowercase();
        let path: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
        return Some(RemoteLocation::Http { host_port, path });
    }
    let rest = value.strip_prefix("ssh://").unwrap_or(value);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    let (host, path) = if value.starts_with("ssh://") {
        let (host_port, path) = rest.split_once('/')?;
        (host_port.split(':').next()?, path)
    } else {
        rest.split_once(':')?
    };
    Some(RemoteLocation::Ssh {
        host: host.to_ascii_lowercase(),
        path: path.split('/').filter(|part| !part.is_empty()).collect(),
    })
}

pub(crate) fn resolve_ssh_authority(
    known: &[String],
    host: &str,
    allowed: impl Fn(&str) -> bool,
) -> Option<String> {
    if !tcode_core::pull_request::dns_name(host) {
        return None;
    }
    let named: Vec<_> = known
        .iter()
        .filter(|authority| tcode_core::pull_request::host_name(authority) == host)
        .collect();
    match named.as_slice() {
        [authority] => Some((*authority).clone()),
        [] => allowed(host).then(|| host.to_owned()),
        _ => None,
    }
}
