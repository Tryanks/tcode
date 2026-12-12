use std::{path::Path, process::ExitCode};

fn main() -> ExitCode {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuju");
    let mut dotnet = tcode_services::process::command("dotnet");
    dotnet
        .current_dir(directory)
        .args(["run", "--project", "Tcode/Tcode.csproj"]);
    if !cfg!(debug_assertions) {
        dotnet.args(["--configuration", "Release"]);
    }
    dotnet.arg("--").args(std::env::args_os().skip(1));

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = dotnet.exec();
        eprintln!("Could not start the Tcode desktop build with the .NET 11 SDK: {error}");
        ExitCode::FAILURE
    }
    #[cfg(not(unix))]
    match dotnet.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("Could not start the Tcode desktop build with the .NET 11 SDK: {error}");
            ExitCode::FAILURE
        }
    }
}
