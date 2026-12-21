use std::path::{Path, PathBuf};

use crate::library::VERSION;

const PYPI: [&str; 3] = [
    "https://files.pythonhosted.org/packages",
    "https://pypi.tuna.tsinghua.edu.cn/packages",
    "https://mirrors.aliyun.com/pypi/packages",
];
const GITHUB: &str = "https://github.com/handy-computer/transcribe.cpp/releases/download";

pub(crate) struct Package {
    wheel: &'static str,
    wheel_size: u64,
    wheel_sha256: &'static str,
    build: &'static str,
    build_size: u64,
    build_sha256: &'static str,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) const PACKAGE: Option<Package> = Some(Package {
    wheel: "83/61/045b4540cae41707f09c71b584cf2dfcca9662b874f48fe8ce8a082fba6d/transcribe_cpp_native-0.6.0-py3-none-macosx_11_0_arm64.whl",
    wheel_size: 2_838_179,
    wheel_sha256: "cd55e62b8f164acb44d2a097c1b45ae919d37d819f2b6d86150b08bef44595f8",
    build: "macos-arm64-metal",
    build_size: 2_823_711,
    build_sha256: "fd0449374270bf29e38669dbb503d9ab646b0ee6f04a6fff208f2e76c41bde2a",
});

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) const PACKAGE: Option<Package> = Some(Package {
    wheel: "dd/91/ef1aaf3a0c59aab00cee9c0c7fc86491684b0d2a8f290a9a9fb9b34eed43/transcribe_cpp_native-0.6.0-py3-none-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
    wheel_size: 22_884_839,
    wheel_sha256: "3e3bad2ba39de3ba6ebd3e9bee2a7a8bc50cf90e016394ba5be4d9703af90fbb",
    build: "linux-x86_64-cpu-vulkan",
    build_size: 22_614_272,
    build_sha256: "6c5825c73f98f7413c66450fabb31e9c3213434f9491356aa78e09ea8964da6d",
});

#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub(crate) const PACKAGE: Option<Package> = Some(Package {
    wheel: "17/b6/905482118cf5a6ea1a26fd59ef6aa3aa80f12b9d0e30ca9e08ab2aa04557/transcribe_cpp_native-0.6.0-py3-none-manylinux_2_27_aarch64.manylinux_2_28_aarch64.whl",
    wheel_size: 18_510_152,
    wheel_sha256: "31e6657b3d9f10c2feb9a2b5988f08dda54ffd6c055c583bce774ab9ebc5f789",
    build: "linux-aarch64-cpu-vulkan",
    build_size: 18_271_700,
    build_sha256: "22f68478b923c78cb3a9bd2e7a014dc3f978397db81cffc379d47c53299184f4",
});

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub(crate) const PACKAGE: Option<Package> = Some(Package {
    wheel: "c1/f5/ec28c26e2b922bf108620beff7526b222820f6ed9608ab3216de38f7cb8f/transcribe_cpp_native-0.6.0-py3-none-win_amd64.whl",
    wheel_size: 18_283_895,
    wheel_sha256: "962831b15077339d2b2fbf3a70d8ade163e67941577f5ffbee3797e5a7d20d4f",
    build: "windows-x86_64-cpu-vulkan",
    build_size: 18_044_508,
    build_sha256: "d30604227513b5b6545544940806379b5d4e2349efd47265d4db6611cdab453f",
});

#[cfg(not(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "windows", target_arch = "x86_64"),
)))]
pub(crate) const PACKAGE: Option<Package> = None;

impl Package {
    pub(crate) fn size(&self) -> u64 {
        self.wheel_size
    }

    pub(crate) fn fetch(
        &self,
        speech: &Path,
        mut progress: impl FnMut(u64) -> bool,
    ) -> Result<PathBuf, String> {
        let sources = [
            (
                PYPI.map(|host| format!("{host}/{}", self.wheel)).to_vec(),
                self.wheel_size,
                self.wheel_sha256,
                "engine.zip",
                "transcribe_cpp_native/_native".to_owned(),
            ),
            (
                vec![format!(
                    "{GITHUB}/v{VERSION}/transcribe-native-{VERSION}-{}.tar.gz",
                    self.build
                )],
                self.build_size,
                self.build_sha256,
                "engine.tar.gz",
                format!("transcribe-native-{}", self.build),
            ),
        ];
        let mut failures = Vec::new();
        for (urls, size, sha256, name, dir) in sources {
            if !progress(0) {
                break;
            }
            let archive = speech.join(name);
            match tcode_services::download::fetch(&urls, size, sha256, &archive, &mut progress) {
                Ok(()) => {
                    let unpacked = speech.join("engine.part");
                    if unpacked.exists() {
                        std::fs::remove_dir_all(&unpacked).map_err(|error| {
                            format!("could not write {}: {error}", unpacked.display())
                        })?;
                    }
                    tcode_services::download::unpack(&archive, &dir, &unpacked)?;
                    std::fs::remove_file(&archive).map_err(|error| {
                        format!("could not remove {}: {error}", archive.display())
                    })?;
                    return Ok(unpacked);
                }
                Err(error) => failures.push(error),
            }
        }
        Err(failures.join("; "))
    }
}

pub(crate) fn installed(engine: &Path) -> bool {
    std::fs::read(engine.join("contract.json"))
        .ok()
        .and_then(|contract| serde_json::from_slice::<serde_json::Value>(&contract).ok())
        .is_some_and(|contract| contract["version"] == VERSION)
}
