# Roblox Open Cloud on Windows

Use **Open Cloud** in the Roblox project controls to inspect a destination, upload a reviewed Studio export or check an earlier submission. The panel is optional. Opening it reads a local receipt. It makes no Roblox requests until you approve an action in a Windows dialog.

Use a trusted project folder with Roblox enabled. Plugin safe mode and project restrictions still apply. The desktop checks the folder, trust and permissions again before each request. Chat, a Studio plugin, and the Hub cannot grant these approvals.

## Choose a destination

| Destination | Required Roblox visibility | Available actions |
| --- | --- | --- |
| **Private development** | Private | Check the experience and place, inspect a synthetic fixture, create a restricted PNG image, message test servers, save a place and separately publish to this private place |
| **Public release** | Public | Check the experience and place, save a place and separately publish to this public place |

Each destination has a separate key and save history. There is no automatic promotion between them. A mismatch in visibility blocks changes. The app cannot determine whether a private experience contains production data. Use a dedicated test experience with synthetic data only.

1. In Creator Dashboard, copy the experience's **Universe ID**, the intended **Place ID**, and the experience owner's **User ID** or **Group ID**. A group-owned experience needs its group ID even when you use a user-owned key.
2. [Create a dedicated Roblox API key](https://create.roblox.com/docs/cloud/auth/api-keys). Select the specific experience wherever available. Restrict source IPs and expiry. Use different keys for development and release. The app cannot inspect the key's full privileges.
3. In **Open Cloud**, choose the destination. Enter the IDs as shown, select the owner type, and confirm your authority for that destination. Choose **Review development setup…** or **Review release setup…**.
4. Check the IDs in the native confirmation. Enter the key only in the masked Windows dialog and select **Store key**. Clear your clipboard afterward. Never put a key in a project file, prompt, chat or screenshot.
5. Choose **Check destination…**. Review the owner, names, IDs, visibility, start place indicator and server size. A locally saved key alone says nothing about current Roblox access. A successful metadata check also cannot guarantee permission to upload or publish.

The check uses the [Universe](https://create.roblox.com/docs/cloud/reference/features/universes) and [Place](https://create.roblox.com/docs/cloud/reference/features/places) resources. Before every fixture read or remote change, the desktop fetches the current owner, visibility and exact place again.

## Grant only the permissions you need

Start with access to read the experience and place. Add only the operations you intend to use. Roblox lists [available scopes and resource restrictions](https://create.roblox.com/docs/cloud/reference/scopes). An account may also need the corresponding group role.

| Activity | Additional Roblox access |
| --- | --- |
| [Read a test entry](https://create.roblox.com/docs/cloud/reference/features/storage.md) | Standard DataStore entry read access, `universe-datastores.objects:read` |
| [Upload a PNG](https://create.roblox.com/docs/cloud/guides/usage-assets) | Asset write access for the intended creator, `asset:write` |
| [Send a test message](https://create.roblox.com/docs/cloud/guides/usage-messaging) | `universe-messaging-service:publish` for the private test universe |
| [Save a place](https://create.roblox.com/docs/cloud/guides/usage-place-publishing) | `universe-places:write` for that experience |
| [Publish a place](https://create.roblox.com/docs/cloud/guides/usage-place-publishing) | A **user-owned** key with `universe:publish` as well as save access. Roblox does not grant publish access to group-owned keys. |

The desktop requires connector read access for remote actions. Changes also require connector write access and must pass irreversible-action restrictions. Messages respect announcement restrictions and publication respects publishing restrictions. A Windows approval cannot override a restriction.

## Test in private development

- **Inspect a DataStore fixture** reads one active standard DataStore entry. For a synthetic fixture named `alpha`, use store `AgentHarnessDev`, scope `fixtures` and key `test-alpha`. Enter only `alpha`. Fixture and topic suffixes accept 1–40 ASCII letters, digits, dashes or underscores. No listing, general player lookup or DataStore writes are available. Entries with associated users are refused. The structural preview shows limited fields, small integer counters and booleans. It hides text contents and omits sensitive-looking fields. Field names and numbers can still identify someone. Use synthetic data only.
- **Upload a restricted image** creates one new image under the configured creator. Choose a reviewed local PNG up to 4096 × 4096 and 20 MB. Check the local file name, size and SHA-256 before sending. The request asks for restricted privacy and sets the [maximum upload fee](https://create.roblox.com/docs/cloud/reference/features/assets.md) to 0 Robux. An upload can consume quota. Check moderation and sharing permissions in Creator Dashboard.
- **Message development servers** sends one plain test announcement of up to 256 UTF-8 bytes to `AHDev-` plus your topic suffix. For example, enter `updates` to reach subscribers of `AHDev-updates`. Review the entire message. Every subscribing server may act on it and the message cannot be withdrawn. Acceptance does not confirm delivery.

## Save first, then decide whether to publish

1. Export the place in Studio as `.rbxl` or `.rbxlx` in the trusted project folder on a local drive. The desktop accepts exports up to 20 MB. Review all content including scripts and metadata. File checks cannot detect everything inside a binary export. Use Studio directly if your edits involve EditableImage, EditableMesh, PartOperation, SurfaceAppearance or BaseWrap. [Roblox documents limitations for these instance types](https://create.roblox.com/docs/cloud/guides/usage-place-publishing).
2. Select the intended destination. Choose **Save unpublished version…**, pick the file and confirm the exact place, filename, size and digest. This requests a new unpublished version. Collaborators may see it.
3. If Roblox is processing the upload, choose **Check upload status…** to read its result once. Wait for a confirmed unpublished version. The panel never polls or retries a write by itself.
4. Verify the saved work and coordinate with collaborators. A newer version could have appeared. The desktop does not lock Roblox Studio or prevent concurrent edits.
5. To publish, expand **Publish the reviewed file**. Type the exact phrase shown for the place and saved revision. Choose **Review development publish…** or **Review public publish…**, then select the same file again. Changed bytes require another save. Review the destination and approve the separate Windows publication dialog only if ready.
6. Publishing uploads the same bytes again as a **new published version**. It can affect players on new servers. It does not change the experience's visibility or restart existing servers. Check the upload result and then verify it in Creator Dashboard. A further publish requires a fresh confirmed save.

The desktop uses the [Assets API place workflow](https://create.roblox.com/docs/cloud/guides/usage-place-publishing). It sends `PATCH /assets/v1/assets/{placeId}` with an explicit `published` flag. It checks `GET /assets/v1/operations/{operationId}` for the previously accepted upload. Acknowledging receipt of bytes alone never marks the version as published.

## Recover or disconnect

- **Pending** means Roblox returned an operation ID. Reopen the same destination and use **Check upload status…**. This only reads that recorded operation.
- **Outcome unknown** can follow a timeout, interruption or incomplete reply. Stop and inspect Creator Dashboard. Check the asset, place version history or server logs. Confirm the outcome before choosing **Already checked Creator Dashboard? → Close local tracking…**. Clearing tracking cannot cancel or undo a request. Repeating it may create another version, image or announcement.
- **Access changed** means the setup may need review. Resolve outstanding work first. Use **Manage local key → Forget local setup…** and set up the destination again. This removes the local key and tracking for that destination. Revoke or rotate the key separately in [Creator Dashboard](https://create.roblox.com/docs/cloud/auth/api-keys). If you lose the original profile or project access, revoke the key there directly.
- **Connection failed** can indicate a key scope, owner, firewall or rate limit issue. Verify access to `apis.roblox.com` over direct HTTPS. The desktop does not follow redirects, use a browser session or forward the account's Windows login. It caps responses at 256 KiB and fixture previews at 8 KiB.

Windows Credential Manager stores the API key per profile, project and destination. The local profile holds a Windows-protected record of the destination, permission binding, and latest operation details such as IDs, timestamp and file digest. Activity records the action, destination IDs and outcome. It excludes the API key, file contents, announcement text and fixture data. The project folder never receives an Open Cloud configuration file.
