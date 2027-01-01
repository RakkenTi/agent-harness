# Game Wiki

Open `index.html` in a current desktop browser with the two adjacent scripts and stylesheet. No server, installed packages, external requests or model calls are required. All work stays in memory until you download a file. Save your private archive before closing or refreshing.

## Try it

1. Copy the CSV example below into a new UTF-8 file and choose **Import snapshot**. Review Signal pulse and approve it as canon.
2. In a second copy, change version `1.0` to `1.1` and change the charge count to 5. Import the file and compare the revisions under **Patch history**.
3. Review the public fields, approve the latest revision and save the standalone HTML file. Only approved, unrestricted pages appear.
4. Save the private archive separately. Opening a trusted archive replaces the in-memory collection and restores its approvals. Anyone who can edit the JSON can change them. Always review the export preview.
5. Open **Review sources**. Choose the example source and check its page versions. Use **Refresh linked pages** with another revision. Review the confirmation. Approval stays with the older revision.

## Connection contract

An optional host may open this reviewed local package. The owner selects one file in the editor. No IPC, directory scan, automatic connection, account, engine, upload or publication is involved. Keep the runtime files together and read-only. Remove the folder to remove the extension. Downloads remain with their owner.

Each snapshot is a UTF-8 JSON object with exactly four fields.

| Field | Meaning |
| --- | --- |
| `format` | Literal `game-wiki/1` |
| `source`, `version` | Stable non-sensitive labels, 1–80 ASCII letters, digits, dots, underscores or hyphens, starting with a letter or digit |
| `entries` | 1–500 objects. A partial import updates only listed IDs. |

Each entry requires the following fields. Extra or duplicate keys reject the entire import.

| Field | Allowed values |
| --- | --- |
| `id` | Stable global page ID, 1–64 lowercase letters, digits or hyphens, starting with a letter |
| `kind` | `stats`, `writing`, `gameplay`, `location`, `lore`, `character`, `ability`, `item`, `enemy` or `mechanic` |
| `title`, `text` | Plain text up to 140 and 16,000 characters respectively. Only stats pages can omit prose by supplying an empty string. |
| `stats` | Up to 64 numeric fields. Use short ASCII names starting with a letter, then letters, digits, spaces, hyphens or underscores. Stats pages need at least one. Use safely representable JavaScript numbers. |

Each page keeps one source label across imports and archive restores. Give a different source its own page ID. JSON numbers may include exponents but must round-trip without a change in decimal value, fit in 48 characters and have magnitude at most 9007199254740991. For example, `1.200e1` and `12` are equal. A stat such as `12.00000000000000001` would round to 12 and stops the import.
| `private`, `spoiler`, `unreleased` | Three explicit booleans. Any true flag excludes the entire page. Split mixed-visibility material into separate pages. |

## Balance tables

Use **Import snapshot** with a UTF-8 tab-separated file. Each row is a complete page. The header contains `source`, `version`, `id`, `kind`, `title`, `text`, `private`, `spoiler`, `unreleased` and 1–64 numeric columns prefixed with `stat.`. Header order is flexible. Repeat the same source and version on every row. Use literal `true` and `false`. Leave missing numbers empty, with at least one stat per page. A blank removes that stat from the new version. Keep each cell on one line without embedded tabs or quoting rules. TSV and scene numbers must round-trip as plain decimals with up to 48 characters. Trailing fractional zeros are allowed. Formulas and scientific notation are refused.

For a spreadsheet, save a **UTF-8 CSV** with the same columns and decimal rules. Use comma separators, put fields containing commas in double quotes and double any quote inside a quoted field. Keep one physical line per page. The editor reads the selected file directly. It never opens a spreadsheet application or evaluates formulas.

```csv
source,version,id,kind,title,text,private,spoiler,unreleased,stat.Charges,stat.Cooldown
example,1.0,pulse,ability,Signal pulse,"Send a pulse, then wait.",false,false,false,4,2.5
```

## Opt-in Godot stats

**Read Godot scene** accepts a single UTF-8 Godot 4 text scene. It reads the file as text. No script execution, project loading, external links, resource resolution, implicit defaults or runtime-derived values. Use standalone format 3 scenes with simple node headers and one property per line. Strings without escapes, booleans, plain numbers and simple Vector2 or Color properties are supported. Limits are 512 KiB, 128 nodes, 8,192 lines and 4,096 characters per line. For more complex scenes export a reviewed balance table instead.

- Give the root a dedicated `metadata/wiki_source` and `metadata/wiki_version`. One source label represents the complete public set for one scene. Never share that label with other imports.
- Mark a node with `metadata/wiki_public = true` and explicitly set `metadata/wiki_private`, `metadata/wiki_spoiler` and `metadata/wiki_unreleased` to `false`. Any true restriction excludes that node even from the proposed drafts.
- Supply a unique `metadata/wiki_id`, a player-facing `metadata/wiki_title` and a string like `metadata/wiki_stats = "Cooldown=wait_time,Charges=metadata/charge_count"`. Only the named numbers on that node and their display labels enter the stats draft. No script text, node names, property paths, unlisted fields or scene file are copied into the archive.
- Confirm the hold prompt if previously listed pages are absent from the scene's public set. This withdraws approval and puts them on editor hold, including after a marker is removed. Reimport never releases holds. If parsing fails or you cancel, the collection stays unchanged. Hold any known retired pages before exporting.

## Check for stale facts

Choose **Check source** with a selected JSON, CSV, TSV or standalone scene file. Change a stat in a copy and check again. A changed page goes on hold and keeps its previous value. Release the hold only after review.

The editor compares the latest imported fields and version for each page, ignoring editorial revisions. Missing JSON or table rows retain their earlier status. Each scene covers its entire public set, so a missing public marker counts as a mismatch. New IDs are counted and skipped. The check records the revision index, source version, local time and outcome in the private archive. It leaves approval history alone and saves no candidate values or filenames. This is a point-in-time comparison. Verify the file and label yourself. Failed checks leave the collection unchanged.

Use **Review sources** to compare dates, versions, mismatches, unchecked pages and holds by source. Select a page to inspect its history. **Refresh linked pages** requires selecting a file with the same source label. It proposes updates only for known IDs, checks matching versions and preserves existing holds. A new version creates a draft even if its values are identical. Previously imported historical versions and conflicting values under the same version are refused. Source labels and version labels are supplied by the author. Verify the source and chronology yourself. Cancellation or a parse error leaves the collection unchanged. Use **Import snapshot** or **Read Godot scene** separately to add new IDs.

For a complete JSON, CSV or TSV replacement, select **This JSON, CSV or TSV file covers the entire source** before refreshing. Review the missing page count and IDs before confirming. The refresh retracts approvals and holds missing linked pages from that source. Restoring a row still requires review. Leave this option off for partial updates. Scene refreshes always cover the full public set.

Use **Source mismatch** to find blocked pages. Recheck a matching file or import a corrected new version, then review before releasing the hold. A new import clears the check for that page and requires fresh approval. The **Source unchecked** filter shows imports with no check recorded. The export preview counts unchecked pages included by prior approval. Hold uncertain material before export.

## Review and recovery

To retire a page, open its latest revision and choose **Retract revision … and hold**. This clears the approval even if a newer draft exists. Your draft and revision history stay in the private archive. Save that archive after the change. Returning a retracted page to the website requires both fresh approval and removal of the hold.

Review the updated website and replace your old offline HTML file manually. When no pages qualify and at least one is on hold, **Review empty replacement** offers a page with only a heading and an availability notice. Check the preview, confirm your review and open the new download before replacing the old one. Retraction leaves every earlier copy unchanged.

Use **Previous writing available** after refreshing linked stats. When the checked source keeps the same title and prose, **Review previous writing** opens the immediately preceding approved editorial wording in a draft. Compare any numbers in the writing with the current stats. Save the draft and approve it separately. Cancel leaves the refreshed page untouched. This option excludes holds, restrictions, mismatches, source changes, skipped editorial revisions and imported wording changes.

Import order defines per-page history. The patch menu sorts source and version labels alphabetically. Compare each imported revision to its previous source revision by selecting the page in that menu. Repeating unchanged source/version/ID tuples adds no revision. Conflicting values require a new version. Use the same source for updates to an existing ID. A new version or editorial edit starts a draft. Only the latest exact revision can be approved for website export. Editor holds persist across imports. Existing visibility flags can only be cleared by correcting the source and importing a new version. A fresh approval and website review are still required.

The private `game-wiki-archive/1` download includes all history, holds and current canon selections. Limit the collection to 8 MiB, 500 pages and 100 revisions per page. The public HTML contains only kind, title, writing and numeric stats. The editor cannot identify confidential facts hidden in unmarked prose. Review every visible field. Never distribute an archive or the editor directory.
