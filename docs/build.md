# Build and test Agent Harness Desktop

Use a clean checkout on the target operating system. Install the [Tauri 2 build prerequisites](https://v2.tauri.app/start/prerequisites/), stable Rust, Node.js 24, Git and Python 3.12. Windows builds also need the MSVC toolchain. The installer needs PowerShell 7, the .NET Framework compiler and NSIS 3.

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm run build
npm test -- --maxWorkers=2 --testTimeout=30000
python -B scripts/release-test.py
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib
```

Use an ordinary user account. Some tests create isolated Git repositories and temporary files. Ignored tests can require external programs, separate devices or live accounts. Read each test before opting in. Keep any account-backed runs separate from ordinary tests.

## Build on Windows

```powershell
./scripts/windows-build.ps1
./scripts/windows-package.ps1 -Image src-tauri/target/release/agent-workspace.exe -Version 1.0.0 -OutDir dist/windows
python -B scripts/release-package.py windows 1.0.0
```

The build script remaps local source paths. The installer packager checks the executable and bundles the two license documents. Run `scripts/windows-test.ps1` on a disposable Windows test host for setup, recovery and uninstall checks. Both installer scripts accept `-MakeNSIS` with the full path to a trusted NSIS compiler.

## Build on Linux or macOS

```sh
cargo build --manifest-path src-tauri/Cargo.toml --locked --release --features custom-protocol
```

Run the matching packaging command on that same host with an empty target output directory.

| Target host | Command |
| --- | --- |
| Fedora 45 x86_64 | `python3 -B scripts/release-package.py fedora 1.0.0` |
| Ubuntu 24.04 amd64 | `python3 -B scripts/release-package.py linux 1.0.0` |
| Apple silicon macOS | `python3 -B scripts/release-package.py macos 1.0.0` |

The packaging tools verify the package before writing its checksum. The macOS packaging step applies an ad hoc signature for local code integrity. Distribution does not include a publisher signing key or automatic update configuration.

## Hosted verification

The [native workflow](../.github/workflows/native-release.yml) runs by manual dispatch from the default branch of the public repository. It uses standard runners, read-only repository access and no deployment keys. Select one target or all four. Fetch the package and checksum from each successful build promptly. Workflow artifacts expire after one day. Review and publication are separate steps.
