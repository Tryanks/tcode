# Contributing to Tcode

Read the [code of conduct](CODE_OF_CONDUCT.md). Use a current .NET 11 SDK and a native toolchain supported by [Fuju](https://github.com/eimsound/Fuju). Run these commands from the repository root.

```console
dotnet build -warnaserror
dotnet test --no-build
dotnet publish src -c Release
```

## Design principles

* Keep the application a transparent interface to coding agents. Show the prompt and attachments that will reach each agent. Surface its actual output, capabilities and permission requests. Deny unsupported operations. Keep provider-specific wire formats in `src/Agents`.
* One process owns the library and active turns. Windows are views of that workspace. Each has its own navigation, editor buffers and drafts. Follow the existing `Workspace` locking and snapshot boundaries. Marshal notifications onto the owning window and release listeners on unmount.
* Use C# for all application and test code. Prefer Fuju.Fluent controls, theme tokens and the official toolkit. Browser windows must run through Tryanks.Fuju.Web from the same program, with the same components. Avoid platform-specific UI unless the platform capability requires it.
* Keep a single owner for each behavior. Test a realistic interaction or an observable contract, including error paths and cancellation. Never use a live account to create or edit pull requests in automated tests.
* Validate a narrow and a desktop layout after visible changes. Exercise the published application, including the browser assets. Use disposable directories, projects and agent profiles for testing. Document changes to stored data or agent protocols and say which operating systems and actual agents you exercised.

## Layout

`src/TcodeApp.cs` owns startup and the browser server. `Shell` composes the window. `Workspace` manages running turns and decisions. `Library` holds immutable snapshots. Each feature directory owns its services, views and matching tests in `tests`.

Report a reproducible issue with the OS, SDK, component versions and redacted steps. Include the relevant commands and any verification gaps in a pull request.
