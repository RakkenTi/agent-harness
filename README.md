# Agent Harness Desktop

Agent Harness helps you split work into assignments, review each worker's changes, and keep the evidence for a decision alongside the task. You can start with a folder and a local task board. Model use is optional.

[Downloads and checksums](https://github.com/RakkenTi/agent-harness/releases/latest) · [Installation and recovery](docs/install.md) · [Build and test](docs/build.md) · [Adapter contract](docs/adapters.md)

## Choose a desktop

| System | Package | What you can use |
| --- | --- | --- |
| Windows x64 | Current-user setup | Full supervisor with Git worktrees, scheduling, worker controls, side chats, activity, diagnostics, verification, terminal, tray and optional local integrations |
| Fedora 45 x86_64 | RPM | Portable desktop with project conversations, notes, task boards, library, project knowledge, checks and review of proposed text edits |
| Ubuntu 24.04 amd64 | DEB | Portable desktop with the same review workflow and Linux desktop integrations |
| macOS on Apple silicon | App archive | Portable desktop with the same local project and text review workflow. Some Linux-specific providers, notifications and helpers are unavailable. |

The portable desktop can coordinate up to eight independent text assignments. Windows has additional controls for scheduling, running tools and isolating worker edits. See **Desktop capabilities** or the relevant settings page for the features available on the current host.

## Try it without a model

1. Open a disposable project folder and check its path. Start with read access.
2. Open **Task board**. Add two tasks with owners and acceptance criteria. Inspect the second and add the first as a prerequisite.
3. Move both to review. Save a note on the second, reopen the board and confirm that the note returned.
4. Approve the first task, then the second. Reopen just the second with feedback. The first should stay complete.

On Windows, inspect an assignment in **Activity** and use **Ask in side chat** for a local status check. Use **Verification** for technical evidence. A successful check and your approval are recorded separately.

## Install the six creative tools

In version 1.0.2, open **Settings → Plugins → Install creative tools**. Review the local installation for your account. Open Studio or Game Wiki, or choose the setup action for Blender or Godot. The two editor add-ons need separate installation and activation in their editor. ElevenLabs and Meshy offer local planning and separate approval for paid generation. See the [tool guides](companions/README.md).

Ask “What can you do with the Godot plugin?” to check what the desktop can tell you locally. A verified installation alone cannot establish that an editor or provider is connected. No account, network request or generation is needed for this status check.

## Before running a worker

* Install and sign in to a compatible local Codex CLI for account-backed requests. Availability depends on the CLI, your account and the requested capability. No model, account, API credit or subscription is included.
* Review **Model providers** before enabling alternatives. A routing preference does not grant permission to share text, authorize a charge or prove remaining credit. Unconfirmed costs keep their reservations. The shared budget view shows where those holds came from.
* Trust only projects whose code you are willing to run. Project checks and local programs can use your operating-system permissions. A read-only model request may still be able to read files outside the project. Check the task, allowed paths, provider and relevant inputs before sending.
* Save or commit existing work first. The Windows editing workflow can initialize Git, commit verified changes and deliver to a configured branch when permitted. Check your Git name, email, branch and remote before granting access. Use a project-specific identity if needed. Publishing requires separate approval.
* Add-ons and remote collaboration require their own setup and permissions. This distribution includes no hosted service, private project data, external editor installation or paid media account.

## Release policy

Version 1.0.2 uses the same profile as 1.0.0 and 1.0.1. Quit and back up your profile before the one-time manual upgrade. On Windows, the official 1.0.2 build checks a signed release catalog and installs updates when idle by default. Open **Settings → App updates** to check now, receive notifications only or switch to manual updates. Existing preferences carry over.

The [installation guide](docs/install.md) covers verification and recovery. Manual downloads include SHA-256 checksums and have no publisher code signature. The Apple silicon bundle has an ad hoc signature and is unnotarized. Linux and macOS use manual upgrades. Keep the operating system's trust settings in place.

Original project code is available under the [MIT License](LICENSE). The separate [Blender extension](companions/blender-live/) uses GPL-3.0-or-later. Dependencies retain their own [licenses and notices](THIRD-PARTY-NOTICES.txt).
