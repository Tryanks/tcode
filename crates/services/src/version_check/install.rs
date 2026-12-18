use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tcode_protocol::{UpdateMode, UpdateWay};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binary {
    Desktop,
    Headless,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfInstall {
    pub binary: Binary,
    pub way: UpdateWay,
    pub target: Option<PathBuf>,
}

impl SelfInstall {
    pub fn mode(&self) -> UpdateMode {
        self.way.mode()
    }

    pub fn asset(&self, version: &str) -> String {
        asset_name(self.binary, version, OS, ARCH)
    }

    pub fn inner(&self, version: &str) -> String {
        inner_path(self.binary, version, OS, ARCH)
    }
}

const OS: &str = if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(windows) {
    "windows"
} else {
    "linux"
};

const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};

fn asset_name(binary: Binary, version: &str, os: &str, arch: &str) -> String {
    match (binary, os) {
        (Binary::Desktop, "macos") => format!("tcode-{version}-macos-{arch}.dmg"),
        (Binary::Desktop, "windows") => format!("tcode-{version}-windows-{arch}.zip"),
        (Binary::Desktop, _) => format!("tcode-{version}-linux-{arch}.tar.gz"),
        (Binary::Headless, "linux") => format!("tcode-headless-{version}-linux-{arch}.tar.gz"),
        (Binary::Headless, _) => format!("tcode-headless-{version}-{os}-{arch}.zip"),
    }
}

fn inner_path(binary: Binary, version: &str, os: &str, arch: &str) -> String {
    match (binary, os) {
        (Binary::Desktop, "windows") => "tcode.exe".into(),
        (Binary::Desktop, _) => format!("tcode-{version}-linux-{arch}/bin/tcode"),
        (Binary::Headless, "windows") => "tcode-headless.exe".into(),
        (Binary::Headless, _) => "tcode-headless".into(),
    }
}

pub fn detect(binary: Binary) -> &'static SelfInstall {
    static DETECTED: OnceLock<SelfInstall> = OnceLock::new();
    DETECTED.get_or_init(|| {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.canonicalize().ok());
        let owner = exe.as_deref().and_then(|exe| {
            smol::block_on(super::provider_updates::system_package(exe))
                .map(|installation| installation.update.map(|command| command.summary()))
        });
        let env = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        decide(Inputs {
            binary,
            released: option_env!("TCODE_BUILD_VERSION").is_some(),
            explanation: env("TCODE_UPDATE_EXPLANATION"),
            image: env("TCODE_UPDATES").as_deref() == Some("image"),
            sandboxed: env("FLATPAK_ID").is_some() || env("SNAP").is_some(),
            appimage: env("APPIMAGE").is_some(),
            owner,
            writable: exe.as_deref().and_then(Path::parent).is_some_and(writable),
            exe,
            os: OS,
        })
    })
}

struct Inputs {
    binary: Binary,
    released: bool,
    explanation: Option<String>,
    image: bool,
    sandboxed: bool,
    appimage: bool,
    owner: Option<Option<String>>,
    exe: Option<PathBuf>,
    writable: bool,
    os: &'static str,
}

fn decide(inputs: Inputs) -> SelfInstall {
    let way = |mode: UpdateMode| UpdateWay::new(mode);
    let install = |way: UpdateWay, target: Option<PathBuf>| SelfInstall {
        binary: inputs.binary,
        way,
        target,
    };
    if let Some(explanation) = inputs.explanation {
        return install(
            UpdateWay {
                explanation: Some(explanation),
                ..way(UpdateMode::NotifyOnly)
            },
            None,
        );
    }
    if !inputs.released {
        return install(way(UpdateMode::NotifyOnly), None);
    }
    if inputs.image {
        return install(way(UpdateMode::Image), None);
    }
    if inputs.sandboxed {
        return install(way(UpdateMode::Managed), None);
    }
    if inputs.appimage {
        return install(way(UpdateMode::NotifyOnly), None);
    }
    if let Some(command) = inputs.owner {
        return install(
            UpdateWay {
                command,
                ..way(UpdateMode::Managed)
            },
            None,
        );
    }
    let Some(exe) = inputs.exe else {
        return install(way(UpdateMode::NotifyOnly), None);
    };
    if inputs.binary == Binary::Desktop && inputs.os == "macos" {
        return install(way(UpdateMode::DownloadOnly), None);
    }
    let mode = if inputs.writable {
        UpdateMode::InPlace
    } else {
        UpdateMode::NeedsElevation
    };
    install(way(mode), Some(exe))
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".tcode-write-{}", std::process::id()));
    let created = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    created
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> Inputs {
        Inputs {
            binary: Binary::Desktop,
            released: true,
            explanation: None,
            image: false,
            sandboxed: false,
            appimage: false,
            owner: None,
            exe: Some(PathBuf::from("/home/me/.local/bin/tcode")),
            writable: true,
            os: "linux",
        }
    }

    #[test]
    fn only_a_released_build_in_a_place_it_owns_replaces_itself() {
        let mode = |inputs: Inputs| decide(inputs).mode();
        assert_eq!(mode(inputs()), UpdateMode::InPlace);
        assert_eq!(
            decide(inputs()).target.as_deref(),
            Some(Path::new("/home/me/.local/bin/tcode"))
        );
        assert_eq!(
            mode(Inputs {
                writable: false,
                ..inputs()
            }),
            UpdateMode::NeedsElevation
        );
        assert_eq!(
            mode(Inputs {
                released: false,
                ..inputs()
            }),
            UpdateMode::NotifyOnly
        );
        assert_eq!(
            mode(Inputs {
                image: true,
                ..inputs()
            }),
            UpdateMode::Image
        );
        assert_eq!(
            mode(Inputs {
                os: "macos",
                ..inputs()
            }),
            UpdateMode::DownloadOnly
        );
        assert_eq!(
            mode(Inputs {
                os: "macos",
                binary: Binary::Headless,
                ..inputs()
            }),
            UpdateMode::InPlace
        );
        let owned = decide(Inputs {
            owner: Some(Some("sudo apt-get install --only-upgrade -- tcode".into())),
            ..inputs()
        });
        assert_eq!(owned.mode(), UpdateMode::Managed);
        assert_eq!(
            owned.way.command.as_deref(),
            Some("sudo apt-get install --only-upgrade -- tcode")
        );
        assert_eq!(owned.target, None);
        let packaged = decide(Inputs {
            explanation: Some("Update Tcode with pacman".into()),
            ..inputs()
        });
        assert_eq!(packaged.mode(), UpdateMode::NotifyOnly);
        assert_eq!(
            packaged.way.explanation.as_deref(),
            Some("Update Tcode with pacman")
        );
    }

    #[test]
    fn each_build_takes_the_asset_and_file_the_release_workflow_packages() {
        for (binary, os, arch, asset, inner) in [
            (
                Binary::Desktop,
                "linux",
                "x64",
                "tcode-0.6.1-linux-x64.tar.gz",
                "tcode-0.6.1-linux-x64/bin/tcode",
            ),
            (
                Binary::Desktop,
                "windows",
                "arm64",
                "tcode-0.6.1-windows-arm64.zip",
                "tcode.exe",
            ),
            (
                Binary::Desktop,
                "macos",
                "arm64",
                "tcode-0.6.1-macos-arm64.dmg",
                "",
            ),
            (
                Binary::Headless,
                "linux",
                "arm64",
                "tcode-headless-0.6.1-linux-arm64.tar.gz",
                "tcode-headless",
            ),
            (
                Binary::Headless,
                "macos",
                "arm64",
                "tcode-headless-0.6.1-macos-arm64.zip",
                "tcode-headless",
            ),
            (
                Binary::Headless,
                "windows",
                "x64",
                "tcode-headless-0.6.1-windows-x64.zip",
                "tcode-headless.exe",
            ),
        ] {
            assert_eq!(asset_name(binary, "0.6.1", os, arch), asset);
            if !inner.is_empty() {
                assert_eq!(inner_path(binary, "0.6.1", os, arch), inner);
            }
        }
    }
}
