# Signed draft contributions

Use [the editorial example](./contributions.example.json) as a text-only API 1 manifest.
It contains a researcher specialty, a local heading check and a three-step editorial
workflow. The native contract tests sign and install this exact file in memory.

## Try a disposable example

Run this from the repository root with Node. It verifies the signature and writes a
new package in a fresh temporary directory. The one-use private key stays in memory.
Save the printed public fingerprint to compare during installation. Production updates
must use the original publisher key from a separate signing environment.

```js
const crypto = require('node:crypto')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const bytes = fs.readFileSync('src/addons/contributions.example.json')
const pair = crypto.generateKeyPairSync('ed25519')
const raw = Buffer.from(pair.publicKey.export({format:'jwk'}).x, 'base64url')
const signature = crypto.sign(null, bytes, pair.privateKey)
if (!crypto.verify(null, bytes, pair.publicKey, signature)) throw Error('Signing failed')
const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'draft-')), 'editorial.ahplugin')
fs.writeFileSync(file, JSON.stringify({
  publicKey: raw.toString('base64'), signature: signature.toString('base64'),
  manifest: bytes.toString('base64'), server: ''
}), {flag:'wx', mode:0o600})
console.log(file, crypto.createHash('sha256').update(raw).digest('hex'))
```

1. In a disposable project, install the local package under **Offline MCP extensions**.
   Review its signer, templates and rules, then enable it for this project.
2. Open **Local tools** in chat. Under **Extension drafts** choose **Heading checks**.
   Enter duplicate headings on separate lines and select **Check and preview proposal**.
   Resolve the flagged inputs and check again. Editing a field invalidates the preview.
3. Try **Editorial pass** with no worker selected. Inspect the independent steps and
   the final dependency. **Add to draft** rechecks the assignment and signed package.
   Review the unsent text or copy the checklist into the board's Markdown import preview.
   Dependency hints remain descriptions until you assign dependencies yourself.
4. On Windows, target an existing researcher to see **Terminology specialist**.
   No worker receives a message until you send it. Disable or remove the package
   in project settings when finished.

## Author contract

Keep existing `prompt` and `skill` entries unchanged. Each new entry has `id`,
`kind`, `title`, `body` and a `contribution` object with `version` set to 1.
Use signed `choices` for optional project defaults. Unknown fields are rejected.

| Kind | Contribution fields | Where it appears |
| --- | --- | --- |
| `role` | Required `worker` of `researcher`, `assistant`, `implementer` or `planner`. Optional `checks`. | Only on a matching current Windows worker. It adds scoped instructions to a draft. |
| `recipe` | One to eight `checks`. | Chat and supported worker drafts. Checks run only on supplied fields. |
| `workflow` | One to eight `steps`. Optional `checks`. | Chat with no worker selected. Each step becomes an unchecked task. |

Each check names a unique `title`, an existing `field` from the body and a `rule`.
The rule's `kind` can be `contains` or `excludes` with case-sensitive `text`,
`maxBytes` with an integer `limit` of 1–1024, `uniqueLines` for distinct trimmed
nonempty lines ignoring case, or `relativePath` for a simple slash-separated ASCII
path of up to 180 bytes. The latter checks syntax only. No filesystem access occurs.

Each step has a unique `id`, a `title`, an optional `specialist` naming a role entry
in this manifest and an optional `after` array of distinct earlier step IDs.
The host includes the specialty reference only. It never expands another entry's
instructions implicitly.

The manifest is limited to 16 KiB and 12 entries. Use 1–64 ASCII letters, digits,
underscores or hyphens for IDs. Keep labels to one line and 100 UTF-8 bytes.
Bodies allow 2 KiB and up to 12 distinct `{{name}}` fields of 1 KiB each.
The final proposal must fit 4 KiB including its origin, title and checklist.
Substitution runs once. Credentials and hidden control characters are refused.

Discovery lists titles, kinds and IDs only. The host validates signatures, permission,
project, revision, assignment and inputs again when rendering. Failed checks return
individual results and no draft. The review flow never dispatches a worker, executes
a server, grants access, approves a task or supplies independent acceptance evidence.
Older hosts that reject the new fields require an upgrade to read these packages.
