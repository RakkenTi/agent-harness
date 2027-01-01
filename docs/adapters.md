# Local project providers

The Windows supervisor supports one locally reviewed provider at a time in addition to the bundled metadata tools. A clean checkout needs none. The application never searches the project for a package and never downloads one. A missing or invalid registration leaves the built-in workspace usable.

## API 1

An owner opens **Settings → Plugins → Install project adapter**, selects a reviewed local API 1 JSON file and checks the full SHA-256 in the native prompt against a trusted independent record. Installation starts disabled. Confirm **Enable on next launch**, choose **Quit** and reopen the desktop. Review project trust and approve the integration for each matching project. A connector has separate permissions.

The built-in installer writes a UTF-8 JSON object of at most 256 KiB under the supervisor profile in `adapters-v1/<sha256>.json`. It registers the exact bytes through an atomic replacement of `active.dpapi`. Windows current-user data protection wraps the bytes `agent-adapter-v1\n` followed by an object containing `api` (1), `digest` (lowercase SHA-256) and `enabled` (boolean). The host reads the approval and validates the package under the supervisor lock. Review the installer as well as the package. The approval is local to the Windows account. It does not authenticate a third-party publisher or defend against other programs running with that account's privileges.

The provider object requires `api`, `id`, `version`, `name`, `capabilities`, `markers` and `guidance`. Markers are alternative groups of relative filenames. Each group requires all its files. Project discovery reads metadata and never grants access. Only editing planners, implementers and critics receive bounded guidance. A minimal declaration follows.

```json
{"api":1,"id":"example","version":"1.0.0","name":"Editorial review","capabilities":["project"],"markers":[["article.txt"]],"guidance":"Check links and captions."}
```

Optional capabilities in order are `connector`, `scenarios` and `pairedDelivery`. The [native schema and tests](../src-tauri/src/extensions.rs) define their required records. The connector describes an approved sibling adapter, operation arguments, mapped entries and impact criteria. Scenario checks bind names, method labels and a paired test to a capture. Paired delivery requires both previous capabilities and independently validated destinations, tools, source digests, channels and receipts. The host owns native prompts, permissions, scheduling, UI, verification, the release journal and final consent. A run pins the exact package digest. Connector approval binds the selected project and bridge independently.

## Trust and lifecycle

This interface is for **trusted first-party deployments only**. A provider with mapping or delivery helpers contains executable Python. Treat installing that provider like installing native application code. Those helpers run only through the appropriate host operation. No arbitrary package import, web content injection or third-party marketplace is supported. A worker must never provision an adapter.

Refresh project files after restarting. Review the detected provider in Settings → Plugins. A new digest requires fresh project approval. Disconnect a linked source before replacing a provider. Use **Disable on next launch** and fully quit before using an external provider management tool. Disable or remove the registration to stop loading it. Removing the registration, backup and payloads keeps the host history. Existing pinned runs can be blocked until the exact required version is restored. Check recovery before discarding the old package.
