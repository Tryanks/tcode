use std::path::{Path, PathBuf};

use tcode_core::mention::{AgentTarget, MentionRef};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LinkTarget {
    Web(String),
    Local(PathBuf),
    Thread(OpenThreadAnchor),
    MachineThread(OpenMachineThreadAnchor),
    Annotation(OpenAnnotationAnchor),
    Agent {
        target: AgentTarget,
        machine: Option<String>,
    },
    Project {
        id: String,
        machine: Option<String>,
    },
}

crate::actions!(tcode_markdown @debug =>
    pub struct OpenThreadAnchor { pub thread_id: String, pub position: Option<u64> }
    pub struct OpenMachineThreadAnchor { pub machine: String, pub thread_id: String, pub position: Option<u64> }
    pub struct OpenAnnotationAnchor { pub user_entry_id: String, pub index: usize }
    pub struct EditPendingAnnotation {
        pub index: usize,
        pub anchor_x_bits: u32,
        pub anchor_y_bits: u32,
        pub anchor_w_bits: u32,
        pub anchor_h_bits: u32,
    }
);

impl EditPendingAnnotation {
    pub fn new(index: usize, bounds: gpui::Bounds<gpui::Pixels>) -> Self {
        Self {
            index,
            anchor_x_bits: f32::from(bounds.origin.x).to_bits(),
            anchor_y_bits: f32::from(bounds.origin.y).to_bits(),
            anchor_w_bits: f32::from(bounds.size.width).to_bits(),
            anchor_h_bits: f32::from(bounds.size.height).to_bits(),
        }
    }

    pub fn anchor_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        gpui::Bounds::new(
            gpui::point(
                gpui::px(f32::from_bits(self.anchor_x_bits)),
                gpui::px(f32::from_bits(self.anchor_y_bits)),
            ),
            gpui::size(
                gpui::px(f32::from_bits(self.anchor_w_bits)),
                gpui::px(f32::from_bits(self.anchor_h_bits)),
            ),
        )
    }
}

pub(super) fn mention_for_node(node: &super::nodes::InlineNode) -> Option<(String, String)> {
    let whole = 0..node.text.len();
    let link = node
        .marks
        .iter()
        .find_map(|(range, mark)| (*range == whole).then_some(mark.link.as_ref()).flatten())?;
    let label = node
        .text
        .strip_prefix('@')
        .filter(|label| !label.is_empty())?;
    MentionRef::parse(&link.url)?;
    Some((link.url.to_string(), label.to_owned()))
}

impl OpenThreadAnchor {
    pub fn url(&self) -> String {
        MentionRef::Thread {
            id: self.thread_id.clone(),
            machine: None,
            position: self.position,
        }
        .url()
    }
}

impl OpenMachineThreadAnchor {
    pub fn url(&self) -> String {
        MentionRef::Thread {
            id: self.thread_id.clone(),
            machine: Some(self.machine.clone()),
            position: self.position,
        }
        .url()
    }
}

impl LinkTarget {
    pub(super) fn tooltip_text(&self) -> String {
        match self {
            Self::Web(url) => url.clone(),
            Self::Local(path) => path.display().to_string(),
            Self::Thread(anchor) => match anchor.position {
                Some(position) => format!("{}#{position}", anchor.thread_id),
                None => anchor.thread_id.clone(),
            },
            Self::MachineThread(anchor) => match anchor.position {
                Some(position) => format!("{}@{}#{position}", anchor.thread_id, anchor.machine),
                None => format!("{}@{}", anchor.thread_id, anchor.machine),
            },
            Self::Annotation(anchor) => {
                crate::tr_s!("annotations.show_annotated_text", index = anchor.index)
            }
            Self::Agent { target, machine } => MentionRef::Agent {
                target: target.clone(),
                machine: machine.clone(),
            }
            .url(),
            Self::Project { id, machine } => MentionRef::Project {
                id: id.clone(),
                machine: machine.clone(),
            }
            .url(),
        }
    }

    pub(super) fn open(
        self,
        host: crate::store::ImageHost,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        match self {
            Self::Web(url) => cx.open_url(&url),
            Self::Local(path) => crate::host_file::open(host, &path, window, cx),
            Self::Thread(anchor) => window.dispatch_action(Box::new(anchor), cx),
            Self::MachineThread(anchor) => window.dispatch_action(Box::new(anchor), cx),
            Self::Annotation(anchor) => window.dispatch_action(Box::new(anchor), cx),
            Self::Agent { .. } | Self::Project { .. } => {}
        }
    }
}

pub(super) fn resolve_link(url: &str, base_dir: Option<&Path>, elsewhere: bool) -> LinkTarget {
    if let Some((user_entry_id, index)) = tcode_core::annotations::parse_annotation_uri(url) {
        return LinkTarget::Annotation(OpenAnnotationAnchor {
            user_entry_id,
            index,
        });
    }
    if let Some(path) = file_url_path(url, elsewhere) {
        return LinkTarget::Local(path);
    }
    let decoded_path = match MentionRef::parse(url) {
        Some(MentionRef::Thread {
            id,
            machine: Some(machine),
            position,
        }) => {
            return LinkTarget::MachineThread(OpenMachineThreadAnchor {
                machine,
                thread_id: id,
                position,
            });
        }
        Some(MentionRef::Thread {
            id,
            machine: None,
            position,
        }) => {
            return LinkTarget::Thread(OpenThreadAnchor {
                thread_id: id,
                position,
            });
        }
        Some(MentionRef::Agent { target, machine }) => {
            return LinkTarget::Agent { target, machine };
        }
        Some(MentionRef::Project { id, machine }) => return LinkTarget::Project { id, machine },
        Some(MentionRef::DecodedPath(path)) => Some(path),
        None => None,
    };
    if url.contains("://") || url.starts_with("mailto:") {
        return LinkTarget::Web(url.to_string());
    }

    let mut candidates = vec![url.to_string()];
    if let Some(decoded) = decoded_path.filter(|decoded| decoded != url) {
        candidates.push(decoded);
    }
    let mut index = 0;
    while index < candidates.len() {
        let candidate = &candidates[index];
        for stripped in [strip_line_suffix(candidate), strip_line_fragment(candidate)]
            .into_iter()
            .flatten()
        {
            if !candidates.contains(&stripped) {
                candidates.push(stripped);
            }
        }
        index += 1;
    }

    if elsewhere {
        let path = candidates.pop().unwrap_or_default();
        return if path.starts_with('/')
            || path.starts_with("~/")
            || path.starts_with("~\\")
            || crate::remote::windows_drive_path(&path)
        {
            LinkTarget::Local(PathBuf::from(path))
        } else if let Some(base_dir) = base_dir.filter(|_| url::Url::parse(&path).is_err()) {
            LinkTarget::Local(base_dir.join(path))
        } else {
            LinkTarget::Web(url.to_string())
        };
    }

    for candidate in candidates {
        let candidate = expand_home(&candidate);
        let resolved = if candidate.is_absolute() {
            Some(candidate)
        } else {
            base_dir.map(|base_dir| base_dir.join(candidate))
        };
        if let Some(path) = resolved
            && path.exists()
        {
            return LinkTarget::Local(path);
        }
    }

    LinkTarget::Web(url.to_string())
}

fn file_url_path(url: &str, elsewhere: bool) -> Option<PathBuf> {
    let raw = url.strip_prefix("file://")?;
    let decoded = if let Ok(parsed) = url::Url::parse(url)
        && let Ok(path) = percent_encoding::percent_decode_str(parsed.path()).decode_utf8()
    {
        let path = match parsed.host_str() {
            Some(host) if !host.eq_ignore_ascii_case("localhost") => format!("//{host}{path}"),
            _ => path.into_owned(),
        };
        match path.strip_prefix('/') {
            Some(drive) if crate::remote::windows_drive_path(drive) => drive.to_owned(),
            _ => path,
        }
    } else {
        raw.to_owned()
    };
    if !elsewhere && Path::new(&decoded).exists() {
        return Some(PathBuf::from(decoded));
    }
    let mut path = decoded;
    while let Some(stripped) = strip_line_fragment(&path).or_else(|| strip_line_suffix(&path)) {
        path = stripped;
    }
    Some(PathBuf::from(path))
}

fn expand_home(path: &str) -> PathBuf {
    let Some(rest) = path.strip_prefix("~/") else {
        return PathBuf::from(path);
    };
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(rest))
        .unwrap_or_else(|| PathBuf::from(path))
}

fn strip_line_suffix(path: &str) -> Option<String> {
    let (without_last, last) = path.rsplit_once(':')?;
    if last.is_empty() || !last.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if let Some((without_line, line)) = without_last.rsplit_once(':')
        && !line.is_empty()
        && line.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Some(without_line.to_string());
    }
    Some(without_last.to_string())
}

fn strip_line_fragment(path: &str) -> Option<String> {
    let (without_fragment, lines) = path.rsplit_once("#L")?;
    let (first, last) = match lines.split_once('-') {
        Some((first, last)) => (first, Some(last.strip_prefix('L').unwrap_or(last))),
        None => (lines, None),
    };
    let number = |line: &str| !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit());
    (number(first) && last.is_none_or(number)).then(|| without_fragment.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_resolve_existing_files_and_locations_without_rewriting_web_targets() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "tcode-markdown-links-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src")).unwrap();
        let file = root.join("src/lib.rs");
        std::fs::write(&file, "test").unwrap();
        let spaced = root.join("src/my (file)#1.rs");
        std::fs::write(&spaced, "test").unwrap();

        for target in [
            "https://example.com/docs#L12",
            "custom://resource",
            "mailto:hello@example.com",
            "missing/file.rs:42",
            "src/lib.rs:line",
            "src/lib.rs#Lx",
        ] {
            assert_eq!(
                resolve_link(target, Some(&root), false),
                LinkTarget::Web(target.into()),
                "{target}"
            );
        }
        for target in [
            "src/lib.rs",
            "src/lib.rs:42",
            "src/lib.rs:42:7",
            "src/lib.rs#L12",
            "src/lib.rs#L12-L24",
            "src/lib.rs:42#L12",
        ] {
            assert_eq!(
                resolve_link(target, Some(&root), false),
                LinkTarget::Local(file.clone()),
                "{target}"
            );
        }
        assert_eq!(
            resolve_link("src/my%20%28file%29%231.rs", Some(&root), false),
            LinkTarget::Local(spaced)
        );
        assert_eq!(
            resolve_link(file.to_str().unwrap(), None, false),
            LinkTarget::Local(file)
        );
        assert_eq!(
            resolve_link("src/lib.rs", None, false),
            LinkTarget::Web("src/lib.rs".into())
        );
        assert_eq!(
            resolve_link("file:///does-not-need-to-exist", None, false),
            LinkTarget::Local(PathBuf::from("/does-not-need-to-exist"))
        );
        assert_eq!(
            resolve_link("file:///tmp/my%20report.pdf#L10-L20", None, false),
            LinkTarget::Local(PathBuf::from("/tmp/my report.pdf"))
        );
        for (target, position) in [
            ("tcode-thread://t-1#42", Some(42)),
            ("tcode-thread://t-1", None),
        ] {
            assert_eq!(
                resolve_link(target, None, false),
                LinkTarget::Thread(OpenThreadAnchor {
                    thread_id: "t-1".into(),
                    position,
                }),
                "{target}"
            );
        }
        for (target, path) in [
            ("/srv/app/out/report.pdf", "/srv/app/out/report.pdf"),
            ("/srv/app/src/lib.rs:42:7", "/srv/app/src/lib.rs"),
            ("file:///srv/app/src/lib.rs:42:7", "/srv/app/src/lib.rs"),
            ("~/downloads/archive.tar.gz", "~/downloads/archive.tar.gz"),
            ("src/lib.rs#L12", "/srv/app/src/lib.rs"),
            ("src/my%20file.rs", "/srv/app/src/my file.rs"),
            ("src/file%23L10.rs", "/srv/app/src/file#L10.rs"),
            ("C:\\app\\src\\lib.rs:42", "C:\\app\\src\\lib.rs"),
        ] {
            assert_eq!(
                resolve_link(target, Some(Path::new("/srv/app")), true),
                LinkTarget::Local(PathBuf::from(path)),
                "{target}"
            );
        }
        for target in ["https://example.com/docs#L12", "data:text/plain,hello"] {
            assert_eq!(
                resolve_link(target, Some(&root), true),
                LinkTarget::Web(target.into()),
                "{target}"
            );
        }
        assert_eq!(
            resolve_link("tcode-agent://codex/gpt-5.4", None, false),
            LinkTarget::Agent {
                target: AgentTarget::Model(tcode_core::collaboration::ModelRef {
                    provider: agent::ProviderKind::Codex,
                    profile_id: None,
                    model: "gpt-5.4".into(),
                }),
                machine: None,
            }
        );
        assert_eq!(
            resolve_link("tcode-project://p1@mac", None, false),
            LinkTarget::Project {
                id: "p1".into(),
                machine: Some("mac".into()),
            }
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
