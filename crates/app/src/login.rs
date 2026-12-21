#[cfg_attr(target_os = "macos", path = "login/macos.rs")]
#[cfg_attr(target_os = "windows", path = "login/windows.rs")]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    path = "login/linux.rs"
)]
mod native;

pub(crate) use native::Registration;

#[cfg(target_os = "macos")]
pub(crate) use native::launched;

#[cfg(not(target_os = "macos"))]
const FLAG: &str = "--at-login";

#[cfg(not(target_os = "macos"))]
pub(crate) fn launched() -> bool {
    std::env::args().any(|arg| arg == FLAG)
}

#[cfg(not(target_os = "macos"))]
fn executable() -> Result<String, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    match executable.to_str() {
        Some(path) => Ok(path.to_owned()),
        None => Err(format!("{} is not Unicode", executable.display())),
    }
}
