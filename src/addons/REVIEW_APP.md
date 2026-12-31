# Offline review app for signed tools

The host supports a bounded subset of [MCP Apps 2026-01-26](https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx). A signed tool can offer a standard table or define its own panel with filters, grouped cards, expandable breakdowns and side-by-side comparisons. Closing the view discards its selections. The original report remains available.

## Try it

Enable the signed extension for the project and grant its report tool. Enter ordinary text, check **Request the local review app with this call**, choose **Review tool call** and confirm the native prompt. This consumes one tool call under the normal daily limits. After the result arrives, choose **Open review app**. Opening, interacting and closing require no further calls. The checkbox resets after each call.

## Author contract

1. Add `{"id":"report","name":"Report","reviewApp":true}` to the signed manifest's tool list. Package a copy of [review-app.html](review-app.html) inside the server executable. Sign the updated package normally. An update requires fresh grants.
2. Use the isolated stdio protocol version `2025-11-25`. Return `capabilities.tools` and `capabilities.resources` as objects. Only an opted-in call advertises `capabilities.extensions["io.modelcontextprotocol/ui"].mimeTypes` containing `text/html;profile=mcp-app`. Ordinary calls and connection checks must also work without this capability.
3. Return exactly the signed tools in one `tools/list` page. For the example, the entry is

   ```json
   {
     "name": "report",
     "inputSchema": {
       "type": "object",
       "properties": {"text": {"type": "string"}},
       "required": ["text"],
       "additionalProperties": false
     },
     "_meta": {"ui": {"resourceUri": "ui://agent-harness/review-v1.html"}}
   }
   ```

4. Return ordinary displayable text from `tools/call`. An optional table can accompany it.

   ```json
   {
     "content": [{"type": "text", "text": "Two rows"}],
     "structuredContent": {"columns": ["Name", "Count"], "rows": [["One", 20], ["Two", 3]]}
   }
   ```

   Use 1–8 unique column names up to 80 bytes each, 1–100 rectangular rows and at most 32 KiB of encoded table data. Cells may contain ordinary nonempty strings up to 512 bytes, booleans or safe integers. Without a valid table the view uses the first 100 lines of the text report.
5. Handle one `resources/read` for that exact URI in the same session. The result must contain a `contents` array of one object with exactly three fields. Set `uri` to the declared URI, `mimeType` to `text/html;profile=mcp-app` and `text` to the exact reviewed file. Only CRLF to LF normalization is allowed. A missing or altered resource cannot open. The host never retries the tool to obtain a view.

## Signed input forms

Tools without `inputs` keep the required single `text` argument shown above. To offer a form, sign a tool entry like this one. The optional single-line `description` is searchable in the local tool picker. Settings and chat fetch the field definitions and saved choices only for the selected, enabled and granted tool. Selecting or editing a form never starts the server.

```json
{
  "id": "titles",
  "name": "Format titles",
  "description": "Prepare title cards in a chosen style.",
  "reviewApp": true,
  "inputs": [
    {"id": "title", "label": "Title", "control": {"kind": "text", "bytes": 48}},
    {"id": "style", "label": "Style", "control": {"kind": "choice", "options": ["Long", "Brief"]}},
    {"id": "copies", "label": "Copies", "control": {"kind": "integer", "minimum": 1, "maximum": 3}},
    {"id": "numbered", "label": "Numbered", "control": {"kind": "boolean"}}
  ]
}
```

The matching `tools/list` entry uses `name: "titles"`, the selected app's resource metadata, and the following exact `inputSchema` value.

```json
{
  "type": "object",
  "properties": {
    "title": {"type": "string"},
    "style": {"type": "string", "enum": ["Long", "Brief"]},
    "copies": {"type": "integer", "minimum": 1, "maximum": 3},
    "numbered": {"type": "boolean"}
  },
  "required": ["title", "style", "copies", "numbered"],
  "additionalProperties": false
}
```

- All one to eight fields are required in signed order. IDs start with an ASCII letter and contain only ASCII letters, numbers, hyphens and underscores. Keep IDs within 64 bytes and single-line labels within 80 bytes. Each set must be unique without case distinctions. Credential fields are unsupported.
- A text field requires a nonempty value within its UTF-8 byte cap of 1 to 8192. A choice lists 2 to 16 distinct single-line options of up to 80 bytes. Integer bounds are inclusive signed 32-bit integers with the lower bound strictly below the upper. Booleans need an explicit yes or no selection.
- The full compact argument object must fit 8192 bytes. The host displays the values before approval and sends precisely those typed arguments to the selected tool. For example, `{"title":"A","style":"Brief","copies":2,"numbered":false}` preserves both the integer and the boolean. An opted-in app receives the same object in its tool-input notification.
- Only signed list options are eligible for project defaults. In Settings, select the granted tool and open **Project tool defaults**. Saving replaces all previous selections. A tool definition change clears its saved choices on update or rollback. Project reset clears all choices. Entered text, integers and booleans are never saved as defaults.
- A form can use either reviewed document or omit the app entirely. Remote schemas, server-suggested defaults, credentials, file pickers, shell commands and custom control code are unsupported.

## Custom panels

Choose the view labels, order and fields for each tool in its signed manifest. For example, a tool returning a table with columns `Name`, `Group` and `Count` can declare this tool entry.

```json
{
  "id": "report",
  "name": "Report",
  "reviewApp": true,
  "panel": {
    "version": 1,
    "title": "Inventory",
    "columns": ["Name", "Group", "Count"],
    "filter": "Group",
    "views": [
      {"kind": "cards", "label": "Items", "group": "Group", "heading": "Name", "fields": ["Count"]},
      {"kind": "totals", "label": "Breakdown", "group": "Group", "measure": "Count"},
      {"kind": "compare", "label": "Compare", "heading": "Name", "fields": ["Group", "Count"]}
    ]
  }
}
```

Use the same protocol steps as the standard view with these changes.

- Embed [panel-app.html](panel-app.html) unchanged. Declare and serve `ui://agent-harness/panels/report.html` for this example. Replace `report` with the exact signed tool ID. Only that tool's resource is requested.
- Return a valid table with the exact signed column names in order. The host checks the layout before installation and binds it to this table before reading the resource. Mismatched data leaves the plain report available. The server cannot override the layout through tool output.
- Choose one to six views with distinct labels. Titles, labels and column names must be nonempty single lines without surrounding whitespace, at most 80 UTF-8 bytes each. Every field reference must match a column. A list of fields must be nonempty and contain no duplicates. A panel can filter on one optional column. Search is always available.
- Cards show the chosen fields under each row heading. Optionally group the cards by one column. Totals count rows by group or sum a column of safe integers when `measure` is supplied. Totals use exact integer addition. Expand a group for the original rows. Compare shows two chosen rows and can hide equal fields.
- Keep the entire signed manifest within 16 KiB. The protocol session retains its 128 KiB combined response budget and 12-second deadline. Panel state stays inside the temporary frame.

## Isolation and verification

Native code verifies the document before returning a marker bound to the tool and current extension state. The frontend uses its own bundled copy. Two opaque, scripts-only sandbox frames run a proxy and the reviewed document. The proxy negotiates `sandbox-proxy-ready` and `sandbox-resource-ready`. The app exchanges `ui/initialize`, then the initialized, tool-input, tool-result and size-changed notifications, and supports `ui/resource-teardown`. Only the approved text input, text result, validated table and optional signed layout enter the view. The host advertises no app tool calls, links, sampling, context writes, network domains or device permissions. Arbitrary resource code, external navigation and privileged IPC are unsupported.

Changes to the reviewed script require review of its SHA-256 CSP pin in both the document and the desktop policy. On Windows with Edge installed, exercise the production Vite bundle in a fresh offline browser from the repository root.

```powershell
$env:HARNESS_CHECK_REVIEW_APP = '1'
node node_modules/vitest/vitest.mjs run tests/addonsReviewApp.test.ts --maxWorkers=1
```

The native contract tests are `addons::tests::approved_review_app_negotiates_and_reads_only_the_pinned_resource` and `addons::tests::signed_panels_validate_layout_resource_and_result_before_activation`. The UI grant and message ordering tests live in `tests/addons.test.tsx`.
