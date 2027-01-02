# Build and test Agent Harness Desktop

Use a clean checkout on the target operating system. Install the [Tauri 2 build prerequisites](https://v2.tauri.app/start/prerequisites/), stable Rust, Node.js 24, Git and Python with Tk. Use a clean Python 3.14 environment on Windows x64 or macOS arm64. Linux needs OpenSSL development headers (`libssl-dev` or `openssl-devel`), `pkg-config`, the distribution Python 3.11+ with Tk (`python3-tk` or `python3-tkinter`), `xdg-utils` and `gio`. Windows builds also need the MSVC toolchain. The installer needs PowerShell 7, the .NET Framework compiler and NSIS 3.

## Prepare the creative tools

On Windows and macOS only, install the pinned build dependencies into the clean environment.

```sh
python -I -B -m pip --isolated install --require-hashes --only-binary=:all: -r scripts/helper-requirements.txt
```

On every platform, check the [companion sources](../companions/README.md) and stage them in a new directory. On Linux use `python3` for `python` and run the Tk tests in a graphical session or with `xvfb-run -a`.

```sh
python -I -B companions/test_build.py -v
python -I -B scripts/package-companions.py .lab/release-kits
```

The release builder compiles the fixed-route runtime on Windows and macOS. Linux uses the system interpreter in isolated mode. The builder checks both editor archives and verifies the helper with a restricted search path. After changing companion files, retain the previous output separately and stage a fresh set. Never mix an old manifest with a new runtime.

## Build the embedded interface and run checks

Keep the native environment variable set through the Rust build. In PowerShell use the following commands.

```powershell
$env:HARNESS_DESKTOP_COMPANION_DIR = (Resolve-Path .lab/release-kits).Path
$env:VITE_OFFLINE_WORKSPACE = '1'
$env:VITE_DESKTOP_TOOLS = '1'
npm ci --ignore-scripts --no-audit --no-fund
npm run build
Remove-Item Env:VITE_OFFLINE_WORKSPACE, Env:VITE_DESKTOP_TOOLS
```

In Bash use these commands.

```sh
export HARNESS_DESKTOP_COMPANION_DIR="$PWD/.lab/release-kits"
npm ci --ignore-scripts --no-audit --no-fund
VITE_OFFLINE_WORKSPACE=1 VITE_DESKTOP_TOOLS=1 npm run build
```

Then run the checks.

```sh
npm test -- --maxWorkers=2 --testTimeout=30000
python -B scripts/release-test.py
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib
```

Use an ordinary user account. Some tests create isolated Git repositories and temporary files. Ignored tests can require external programs, separate devices or live accounts. Read each test before opting in. Keep any account-backed runs separate from ordinary tests.

## Build on Windows

```powershell
./scripts/windows-build.ps1
./scripts/windows-package.ps1 -Image src-tauri/target/release/agent-workspace.exe -Version 1.0.7 -OutDir dist/windows
python -B scripts/release-package.py windows 1.0.7
```

The build script remaps local source paths. The installer packager checks the executable and bundles the two license documents. Run `scripts/windows-test.ps1` on a disposable Windows test host for setup, recovery and uninstall checks. Both installer scripts accept `-MakeNSIS` with the full path to a trusted NSIS compiler.

## Build on Linux or macOS

```sh
cargo build --manifest-path src-tauri/Cargo.toml --locked --release --features custom-protocol
```

Run the matching packaging command on that same host with an empty target output directory.

| Target host | Command |
| --- | --- |
| Fedora 45 x86_64 | `python3 -B scripts/release-package.py fedora 1.0.7` |
| Ubuntu 24.04 amd64 | `python3 -B scripts/release-package.py linux 1.0.7` |
| Apple silicon macOS | `python3 -B scripts/release-package.py macos 1.0.7` |

The packaging tools verify each package before writing its checksum. The macOS packaging step applies an ad hoc signature for local code integrity. Local builds use manual updates by default.

## Windows release channel

The official Windows build and setup use the same Ed25519 public key. The Windows packaging step in the [workflow](../.github/workflows/native-release.yml) fixes the HTTPS directory, public key and app-only scope. It never needs a signing secret. Leave those values unset for independent builds. The official channel does not supply portable developer tools.

The release operator checks the exact application image from the installer against the build log, then signs the catalog offline. Each catalog identifies one channel, a sequence, issuance and expiration in UTC milliseconds and a compatible release or no release. Use a unique filename for each image. Renew both catalogs with increasing sequences before expiration, at most 31 days from issuance. A release image must be the exact application executable in that setup. A different build, the installer itself or a redirect cannot substitute for it.

Before announcing a release, verify the catalog signatures and the downloaded image through the pinned HTTPS origin. Retain previous setups and backups for recovery. A key change requires a separate approved migration. Never add the private key to a checkout, build log, workflow or release.

## Hosted verification

The [native workflow](../.github/workflows/native-release.yml) runs by manual dispatch from the default branch of the public repository. It uses standard runners, read-only repository access and no deployment keys. Select one target or all four. Fetch the package and checksum from each successful build promptly. Workflow artifacts expire after one day. Review and publication are separate steps.
