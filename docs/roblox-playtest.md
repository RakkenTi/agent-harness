# Roblox Studio multiplayer playtests

Use **Multiplayer playtests** in the Windows Roblox workspace to stage a session, inspect assertions and compare repeat runs. The optional local Studio plugin runs the tests. You can also use the plugin by itself.

## Start with a disposable place

1. In **Roblox Studio controls → Multiplayer**, select **Install in Studio…** and review the Windows confirmation. Restart Studio after installation. If a different copy is present, the desktop preserves it. For manual installation, select **Save Studio plugin…** and review the exported `AgentHarnessPlaytests.lua`. The same file is [in the repository](../roblox-studio/AgentHarnessPlaytests.lua). Keep one copy in Studio’s local Plugins folder and restart Studio. Another installation option is to paste the file into a temporary Script in a blank place and use Studio’s [local plugin save procedure](https://create.roblox.com/docs/studio/plugins). Discard that place.
2. Open a new unpublished local place for the test. A blank baseplate with default player controls works best for the demo. The plugin requires both the place ID and experience ID to be zero. To test your game, first make a separate unpublished development copy. Disconnect any sync tool that could copy temporary scripts back to your project.
3. Open **Agent Harness → Playtests** in Studio. The panel starts in a 480 × 720 floating window. You can resize or dock it. Allow script injection only for the plugin you reviewed. The plugin uses local JSON encoding and needs no HTTP access, API key or cloud deployment.
4. Review your place scripts, including any game adapters. Studio runs them with their usual access. Replace live storage, transactions and outside services with isolated test data. **Do not save or publish the place during a run.**

The plugin uses [StudioTestService](https://create.roblox.com/docs/reference/engine/classes/StudioTestService) to run one local server and up to eight simulated players. For supported contexts and the client argument limitation, see Roblox’s [multiplayer testing notes](https://github.com/Roblox/creator-docs/blob/main/content/en-us/reference/engine/classes/StudioTestService.yaml). Only the server reads test arguments. It coordinates the clients through a per-session event in the test copy.

## Reproduce and correct a duplicate reward

**Studio alone.** Select **Stage duplicate-reward bug**, review the plan and select **Approve and start in Studio**. Inspect the report, then select **Review fixed rewards rerun**. It prepares the affected checks with the same seed and player count. Review and approve this second run. **Stage four-player Signal Relay** starts the same review process with duplicate protection already enabled.

**From the desktop**

1. Connect the intended Studio instance. In its playtest panel select **Enable local bridge**. In the desktop select **Reset four-player demo** and **Reproduce duplicate payout**.
2. Select **Stage for Studio review**. Match the request ID, player count, checks, seed and timeout to the Studio panel. Choose **Approve and start in Studio** there. You can discard a staged request without running it.
3. Wait for Studio to return to edit mode. Select **Refresh result**. If a transport error interrupts staging, refresh the same ID before trying again. **Stop tracking** only clears the desktop’s pending request. To interrupt a running test use Studio’s **Stop** control.
4. Expand **Rewards**. The demo replays settlement twice. With the bug enabled, the three active players receive 20 coins each. The disconnected player receives zero. The server checks the ledger and each eligible client independently reads its replicated balance.
5. Select **Use the one-payout correction in the next demo** and **Prepare corrected rerun**. This switches on a once-per-seat claim guard in the next simulated match. Review the selection and stage it. Approve the new request in Studio. A rewards rerun preserves the original leave and reconnect conditions.
6. Refresh the second result. Each of the three finishers should now have 10 coins, the departed player zero. Look for **Rewards · fail → pass** and the list of checks that were skipped. Select **Profile** on both runs if comparing measurements.

The original **Signal Relay** fixture creates a temporary platform with one lane and one target per player. It checks lobby readiness, seeded team balance, W movement of at least one stud, an F hit within range, one inventory cell, 25 experience points, a departure and replayed rewards. All state lives in the current test. Each check can be selected independently. Lobby readiness and match setup are prerequisites even when omitted from the assertions.

**Read input and gameplay results separately.** A passing key check requires both an unconsumed key-down event and a release event. Studio can [decline virtual input](https://create.roblox.com/docs/reference/engine/classes/VirtualInput) while another window owns input. If virtual input is unavailable in a client, the demo can still try [Humanoid movement](https://create.roblox.com/docs/reference/engine/classes/Humanoid#Move) or a direct demo strike. The server measures displacement or checks range and target health. A passing demo action leaves the unavailable W or F result visible. Focused text boxes, keys already held and consumed events prevent the alternate action. Custom game adapters never run these demo actions.

**Reconnect** requires two through seven initial players. The plugin disconnects the final player and requests one replacement. It checks the returned seat’s score, spectator status and zero payout. Studio may supply a different simulated user. In that case the report marks same-account reconnection unavailable even when seat recovery works. No account progress is copied. A blocked departure leaves the dependent reward check unavailable.

## Exchange JSON without a bridge

Expand **Local JSON handoff**, copy **Plan JSON** to the plugin’s text field and select **Stage pasted request**. After approving the test in Studio, select the same field, use **Select All** and **Copy**, then paste into **Completed report JSON**. The field shows just part of a long line. The summary above it shows totals and up to ten issues. Select **Review pasted report**. The desktop labels the source of pasted results. Treat all game and adapter output as untrusted.

The opt-in bridge creates a non-archivable `BindableFunction` named `AgentHarnessPlaytestsV1` under `ServerStorage`. It accepts only `stage` with a bounded JSON plan, `status` with a run ID and `report` with a run ID. Only a click in Studio can approve a launch. Disabling the bridge removes that endpoint. The plugin retains the latest eight entries in memory. The desktop retains up to eight reviewed reports while the panel stays open.

Plans use `agent-harness.playtest/1`, a fresh 1–64 character ASCII ID made of letters, numbers, underscores or hyphens, a mode of `demo` or `instrumented`, 1–8 players, a seed of 1–2147483647, a 15–180 second timeout and distinct named checks. `demoFault` must be false in instrumented mode. `baselineId` is optional. The plugin rejects extra fields. A plan may contain at most 2 KiB and a report at most 48 KiB.

## Test your game with local adapters

Select **My game adapters** after adding trusted ModuleScripts to the disposable place. The plugin resolves two fixed names. It does not accept a module path or code from the plan.

| ModuleScript | Inputs to `run(check, context)` |
| --- | --- |
| `ServerStorage.AgentHarnessScenario` | `players` holds current players. `roster` holds the original players in slot order. `departed` and `replacement` are optional player objects. `seed` is the plan seed. |
| `ReplicatedStorage.AgentHarnessScenarioClient` | `player`, `slot`, `seed` and `key(name, seconds)`. The helper supports W, A, S, D, E, F and Space for 0.05–1.5 seconds. |

Return three values for a supported step, a boolean result, expected text and observed text. Return `nil` for an unavailable check. Keep each text field short and free of secrets and player names. The client accepts at most 384 UTF-8 bytes per description. Reports retain at most 112 characters per description.

The server calls clients first for `lobby`, `matchmaking`, `movement`, `combat`, `inventory`, `progression` and `rewards`, then asks the server adapter to inspect authoritative state. The built-in `leave` step asks the last client to disconnect and invokes the server adapter after removal. For `reconnect` the replacement client runs first, followed by the server adapter. The built-in `profile` step samples counters directly.

For a minimal adapter check, select only **Join lobby** in a local place using default player spawning. Put this server example in `ServerStorage.AgentHarnessScenario`.

```lua
local Scenario = {}

function Scenario.run(check, context)
    if check ~= "lobby" then
        return nil
    end
    local spawned = 0
    for _, player in ipairs(context.players) do
        if player.Character and player.Character:FindFirstChild("HumanoidRootPart") then
            spawned += 1
        end
    end
    return spawned == #context.roster, "All characters spawned", spawned .. " characters ready"
end

return Scenario
```

Put this client example in `ReplicatedStorage.AgentHarnessScenarioClient`.

```lua
local Client = {}

function Client.run(check, context)
    if check ~= "lobby" then
        return nil
    end
    local deadline = os.clock() + 3
    repeat
        local character = context.player.Character
        if character and character:FindFirstChild("HumanoidRootPart") then
            return true, "Character ready", "Root part visible to client"
        end
        task.wait(0.05)
    until os.clock() >= deadline
    return false, "Character ready", "Missing root part after three seconds"
end

return Client
```

For movement or combat, use `context.key("W", 0.6)` or `context.key("F", 0.15)` in the client adapter and check the resulting game state on the server. A false return means the key could not be confirmed. Report that step as unavailable. The helper uses [Studio virtual input](https://create.roblox.com/docs/reference/engine/classes/UserInputService#CreateVirtualInput) with [SendKey](https://create.roblox.com/docs/reference/engine/classes/VirtualInput#SendKey). It avoids focused text fields and cannot control the operating system. A missing adapter, unsupported key or inaccessible counter cannot demonstrate success.

The four-player demo defaults to 120 seconds. Initial readiness gets up to 60 seconds or 65% of the scenario timeout, whichever is shorter. For movement and combat the demo waits for the avatar and several responsive frames during startup, then checks the client can see its lane before sending a key. A cold multi-client launch can stall individual frames for seconds.

Each client acknowledges a cue before processing it. Movement and combat get up to 22 seconds for the round trip. Other cues get 15 seconds. Missing acknowledgements and unfinished client steps appear separately. Expired cues and overlapping actions are rejected. The overall scenario timeout begins in the test server and still applies to every step. Studio startup and teardown take additional time. Use Studio Stop if a place script prevents the server from responding.

## Inspect measurements and visual feedback

Expand **Performance** and select **Server**, **P1** through **P8**, or **Replacement**. The plugin samples [Roblox Stats](https://create.roblox.com/docs/reference/engine/classes/Stats) at most four times per second on Heartbeat and again when collecting results. Each row shows sample count, average and peak.

| Source | Measurements |
| --- | --- |
| Server and clients | Total memory and Luau heap in MB, instances, moving physics components, incoming and outgoing traffic including separate physics traffic in KB/s, physics step time in ms |
| Server | Scheduler time in ms |
| Clients | Frame time in ms, draw calls and triangles. Choose a 30, 60 or 120 FPS goal to compare sampled frame peaks with the frame budget. |
| Instrumented steps | Elapsed callback time in ms including waits. The longest observed step helps narrow the next investigation. |

Missing counters are reported as unavailable. Luau heap sampling requires memory tracking. Traffic totals cannot identify a costly replicated instance. For specific script CPU hotspots use [Script Profiler](https://create.roblox.com/docs/studio/optimization/scriptprofiler). For frame, rendering and physics scheduling investigate a [MicroProfiler capture](https://create.roblox.com/docs/performance-optimization/microprofiler). This report cannot measure GPU time or account for unsampled spikes.

- **Compare with a prior run** matches scenario type, seed and player count. Mean and peak changes compare the same source, metric and unit. Use the same machine, game revision, camera and checks for a controlled comparison. Different workloads can change the readings.
- **Review a screenshot or clip** opens a local PNG, JPEG, WebP, MP4 or WebM up to 64 MiB. Pause video and add a note to capture its timestamp. Select a previous run to compare media and notes side by side. Keep an original copy of any evidence you need. Files and notes leave the panel when the report is evicted or the panel closes.
- **Prepare correction brief** uses failed check names and standard diagnostic hints only. Inspect the draft before copying or inserting it into chat. The brief excludes game output, identifiers, captured media and notes. Review and approve game edits separately. Choose **Prepare selected rerun**, then inspect the plan before staging it again.

## Recovery and verification

On approval the plugin adds `ServerScriptService.AgentHarnessRunner` and `StarterPlayer.StarterPlayerScripts.AgentHarnessParticipant` as temporary scripts. It records edits with [ChangeHistoryService](https://create.roblox.com/docs/reference/engine/classes/ChangeHistoryService). It refuses name collisions and verifies identity, parent, name, session marker, source and absence of children before cleanup. If Studio crashes, cleanup reports an error or another tool changes a temporary script, **discard the test copy without saving** and reopen a clean copy. Avoid undoing the cleanup into a place you intend to keep.

From the repository root, use the following commands with Node, the project’s existing test dependencies and Lune available.

```text
node roblox-studio/build.mjs
node roblox-studio/build.mjs --check
lune run roblox-studio/tests/unit
lune run roblox-studio/tests/session
lune run roblox-studio/tests/session --handoff | node roblox-studio/tests/handoff.mjs
npx --no-install vitest run tests/robloxPlaytest.test.tsx
```

The [builder](../roblox-studio/build.mjs) assembles a single plugin from local Luau sources. The Lune suites compile the plugin and both embedded runners, and execute them with simulated services and deterministic events. The handoff test uses Node 24 to validate seven simulated reports with the desktop parser. These tests cannot certify live Studio permissions, engine timing, rendering, simulated keyboard support or Studio connectivity. For live acceptance use the four-player procedure above. Confirm the absence of both temporary scripts after the run and after stopping a second session early.
