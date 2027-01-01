# Voice Studio

Open `index.html` with `app.js`, `desk.js` and `studio.css` alongside it. The browser workspace runs offline. No account, API key, server or model is needed. Optional desktop and terminal companions can contact ElevenLabs after explicit approval.

## Try it

1. Choose **Import voice list** and open a list saved by Voice Studio. Pick a voice, enter a character name and choose **Assign voice**. For a completely offline start, use **New cue** for a sound effect.
2. Use **Import TSV** for a script in the format below. Enter planning rates to see how another attempt changes the estimated total.
3. Select a cue and **Attach take**. Choose an existing local MP3 or WAV you may use. Play it, pause, type feedback and choose **Adjust**. Attach a different recording or revise the direction. To accept a take, select it and choose **Accept**.
4. **Revise cue** starts a new revision. Earlier takes, decisions, text and voice IDs remain available from the revision menu. Reassigning a character updates new lines and revisions only. To reopen a decision on the current revision select the accepted take, give feedback and choose **Adjust** or **Reject**.
5. Choose **Save session**. Keep the recordings separately. Reopen the JSON with **Open session**, select a take and choose **Relink audio**. A renamed original works when its file type, size and SHA-256 match. **Save take** downloads the unchanged recording. Only open trusted sessions. A person who edits a session file can alter its decisions and reference digests.

## Optional ElevenLabs companion

Open Voice Studio in **Settings → Plugins**. Read [the desktop guide](VOICE_WINDOW.md) before connecting. For the optional terminal commands, use Python 3.11 or later in the `voice-studio` directory. Use a private writable location for cue files. Commands below assume the exported cue is named `cue.json`. Substitute its actual path.

1. To browse premade voices or check available subscription credits, run one of the lookup commands below. Review the host, type **CONNECT**, then enter a restricted key at the hidden terminal prompt. Never paste a key into a command, browser, cue or session. No key is stored. **NEXT** reads one more page of voices. **SAVE** writes just names and IDs or just subscription counts. Import the file using **Import voice list** or **Read subscription snapshot**.
2. Select a current, unaccepted cue and choose **Prepare an ElevenLabs take → Export current cue**. The file includes a unique ID and only the text and voice ID or effect duration. Directions stay local. Use the offline review command to check the exact payload. It prints the text in the terminal, so avoid shared screens and terminal recording.
3. Only if you intend to use provider credits, review the provider pricing, retention policy, voice rights and account limits. Set a restricted [key quota and scopes](https://elevenlabs.io/docs/api-reference/authentication) in the provider account. Use the generation command only with your own estimate cap. The companion checks the live subscription and asks for a one-time phrase before sending the text. It rechecks the balance and cue immediately afterward. Cancel with Enter or Ctrl+C before confirming. The provider may retain your text and audio.
4. In the new `take-…` folder beside the cue, keep `attempt.json`, `receipt.json` and `take.mp3` together. **Attach take** loads the MP3 for ordinary review and history. If the response is interrupted, charges may still apply. Check provider history and local files before doing anything else. The same request ID in that folder is blocked after an attempt. Moving files, deleting the folder or exporting again can bypass this local duplicate check. Every new export needs fresh confirmation.

The final confirmation expires after 90 seconds including the second account check. A long sleep or a backward clock change also invalidates it. Each new receipt links the recorded attempt, estimate cap and exact audio bytes. The desktop refuses an accidental mix of two take folders. These local records are editable and cannot certify a provider invoice. Older unlinked takes remain available for local playback with unknown cost. They cannot be returned automatically to chat. Check provider history if a charge is unknown or exceeds the estimate.

Offline review

```powershell
python -I -B elevenlabs.py review cue.json
```

Intentional account lookups

```powershell
python -I -B elevenlabs.py voices --online
python -I -B elevenlabs.py balance --online
```

Optional generation command template. Replace CAP with your maximum **estimate** in whole credits from 1 to 4000.

```powershell
python -I -B elevenlabs.py generate cue.json --online --max-estimate CAP
```

The client supports one request at a time with no automatic retries. It checks the [subscription](https://elevenlabs.io/docs/api-reference/user/subscription/get) for a standard active or free plan, sufficient remaining credits and disabled overages. Missing or conflicting overage information blocks generation. This check cannot reserve credits against other applications. The estimate cap cannot enforce the final debit. If you require a binding price quote, leave generation offline.

- [Speech](https://elevenlabs.io/docs/api-reference/text-to-speech/convert) uses Multilingual v2, a [premade voice](https://elevenlabs.io/docs/api-reference/voices/get) without shared rates and a live [standard model multiplier](https://elevenlabs.io/docs/api-reference/models/list). It estimates one credit per UTF-16 unit. Other voices and unknown rates are blocked.
- [Sound effects](https://elevenlabs.io/docs/api-reference/text-to-sound-effects/convert) use SFX v3 with an explicit duration of 0.5–30 seconds and a local prompt limit of 450 UTF-16 units. The estimate uses the [published fixed-duration rate](https://elevenlabs.io/docs/overview/capabilities/sound-effects) of 40 credits per second. Per-account SFX quotes are unavailable. The receipt records a reported credit cost only when the provider returns one.

## Inputs and estimates

- **Import voice list** accepts a local [ElevenLabs voice list response](https://elevenlabs.io/docs/api-reference/voices/search) containing `voices`. Only `voice_id` and `name` are retained. Preview addresses are ignored. Import additional pages separately or add a voice manually. IDs do not imply access or usage rights.
- **Import TSV** reads a UTF-8 tab-separated script without a header. For dialogue, put the assigned character and line in two cells. For an effect, use `@sfx`, target seconds and description. Use a single line per cue without embedded tabs or quoting rules. Assign all characters first. Invalid rows reject the import together.
- **Read subscription snapshot** accepts a local [subscription response](https://elevenlabs.io/docs/api-reference/user/subscription/get) with `character_count` and `character_limit`. Only these counts are used, in memory. The displayed difference describes the supplied file. Its age, authenticity, current credit balance and overage eligibility are unknown.
- Planning rates are optional whole credits per 1,000 UTF-16 units of dialogue or second of sound. The planner and native companion use the same conservative count. An emoji such as 🌊 counts as two units. The local target range for sound effects is 0.1–60 seconds in tenths. The queue total assumes one attempt per current queued, adjusted or rejected cue. Each selected revision also shows a single-attempt estimate. Unknown rates leave applicable estimates unknown. The optional cap warns when that total is exceeded. It does not reserve or enforce spending. No file grants generation permission.

## Privacy and limits

The private session JSON includes names, IDs, prompts, directions, take digests, file sizes, media types and timed review decisions. It excludes recordings, source paths, billing snapshots and planning rates. No automatic persistence. Save before closing or refreshing. Use only files you trust and never enter credentials. The editor holds up to 500 voices, 200 characters, 500 cues, 50 revisions per cue, 24 takes and 100 decisions per revision. JSON and script imports are limited to 4 MiB. Sessions must fit in 4 MiB. Recordings are limited to 32 MiB each and require browser support. Playback and reviewing do not consume provider credits.
