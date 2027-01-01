-- Run with "lune run roblox-studio/tests/session" from the public repository.
local studio = require("./studio")
local Protocol = require("../src/Protocol")
local enable, start = "Enable local bridge", "Approve and start in Studio"
local default = {
    schema = Protocol.schema,
    id = "session_1",
    mode = "demo",
    players = 4,
    seed = 37,
    durationSeconds = 75,
    demoFault = false,
    checks = { "lobby", "matchmaking", "movement", "combat", "inventory", "progression", "leave", "rewards", "profile" },
}
local function execute(options, patch)
    local request = table.clone(default)
    for k, v in pairs(patch or {}) do
        request[k] = v
    end
    local ui = studio(options)
    assert(not ui.bridge())
    ui.click(enable)
    assert(ui.invoke("stage", request).state == "staged")
    assert(ui.invoke("status", request.id).state == "staged")
    assert(ui.invoke("start", request.id).state == "error")
    assert(ui.launches == 0 and not ui.scripts())
    ui.click(start)
    local result = ui.invoke("report", request.id)
    assert(ui.keys == 0, "virtual key left down")
    assert(ui.bindings == 0, "demo movement binding left active")
    if not options or not (options.changed or options.occupied or options.denyEdit) then
        local server, client = ui.scripts()
        assert(not server and not client, "temporary scripts remain")
        assert(ui.launches == 1)
    end
    local counters = {}
    for _, sample in ipairs(result.samples or {}) do
        local key = sample.actor .. "/" .. sample.metric
        assert(not counters[key], "duplicate metric " .. key)
        counters[key] = sample
    end
    return result, counters, ui
end
local function count(r, check, result, actor)
    local total = 0
    for _, row in ipairs(r.assertions) do
        if
            (not check or row.check == check)
            and (not result or row.result == result)
            and (not actor or row.actor == actor)
        then
            total += 1
        end
    end
    return total
end
local function verify(report)
    assert(report.state == "complete", report.detail)
    for _, row in ipairs(report.assertions) do
        if row.result ~= "pass" then
            error(row.check .. " " .. row.actor .. " " .. row.observed)
        end
    end
end

local reported, counters, ui = execute()
verify(reported)
assert(ui.players == 4 and count(reported, "movement", "pass") == 8 and count(reported, "combat", "pass") == 8)
assert(count(reported, "rewards", "pass", "Server") == 4 and count(reported, "rewards", "pass") == 7)
assert(counters["P4/frame"].average == 16 and counters["Server/physics"].average == 2)
assert(not counters["Server/frame"] and counters["Server/phase.rewards"])
assert(counters["P1/luaHeap"].average == 16.3 and counters["P2/physicsReceived"].average == 3)
assert(not counters["P1/scheduler"] and counters["Server/scheduler"].average == 4)
local untracked, noHeap = execute({ noMemoryTracking = true })
assert(count(untracked, "profile", "unavailable") == 5 and not noHeap["Server/luaHeap"])
assert(not ui.invoke("status", reported.id).samples)
ui.close()
assert(not ui.bridge())
print("Simulated the generated plugin, test server and four clients, including departure and profiling.")

local fault, _, bug = execute(nil, { demoFault = true })
assert(count(fault, "rewards", "fail", "Server") == 3 and count(fault, "rewards", "fail") == 6)
bug.click("Review fixed rewards rerun")
assert(bug.launches == 1)
bug.click(start)
local corrected = bug.invoke("report", "nonce_2")
verify(corrected)
assert(corrected.request.baselineId == fault.id and not corrected.request.demoFault)
assert(count(corrected, "rewards", "pass") == 7 and count(corrected, "movement") == 0)
local eight, _, high = execute(nil, { players = 8 })
verify(eight)
print(
    "Reproduced duplicate rewards, approved a focused rerun and ran eight simulated clients ("
        .. high.bytes
        .. " bytes)."
)

local noLeave = execute({ cannotLeave = true })
assert(count(noLeave, "leave", "unavailable") == 1 and count(noLeave, "rewards", "pass") == 0)
assert(count(noLeave, "rewards", "unavailable") == 1 and count(noLeave, "profile") == 5)
local denied = execute({ noFrame = true, noInput = true })
assert(count(denied, "movement", "unavailable") == 4 and count(denied, "combat", "unavailable") == 4)
assert(count(denied, "movement", "pass", "Server") == 4 and count(denied, "combat", "pass", "Server") == 4)
assert(count(denied, "profile", "unavailable") == 4)
local text = execute({ focused = true })
assert(count(text, "movement", "unavailable") == 4 and count(text, "movement", "pass") == 0)
local held = execute({ held = true })
assert(count(held, "combat", "unavailable") == 4 and count(held, "combat", "pass") == 0)
local noEnd = execute({ noEnded = true })
assert(count(noEnd, "combat", "unavailable") == 4 and count(noEnd, "combat", "pass") == 0)
local noBegin = execute({ noBegan = true })
assert(count(noBegin, "combat", "unavailable") == 4 and count(noBegin, "combat", "pass", "Server") == 4)
local cold, coldSamples, coldUI = execute({ delayedInput = true })
verify(cold)
assert(coldSamples["P1/phase.movement"].peak > 8000 and coldUI.acknowledgements > 0)
local late, _, lateUI = execute({ replyLatency = 13.9, duplicate = true }, { checks = { "movement", "combat" } })
verify(late)
assert(late.assertions[1].ms >= 13900 and lateUI.pressed == 8 and lateUI.acknowledgements == 8)
local expired, _, expUI = execute({ expired = 1 }, { checks = { "movement", "combat" } })
assert(count(expired, "movement", "fail", "P1") == 1 and expUI.pressed == 7)
assert(count(expired, "combat", "pass") == 8)
local loss = execute({ lostCue = 1, lostReply = 2 }, { checks = { "movement", "combat" } })
assert(count(loss, "movement", "fail") == 2 and count(loss, "combat", "pass") == 8)
assert(loss.assertions[1].observed:find("No client acknowledgement"))
assert(loss.assertions[2].observed:find("Client acknowledged"))
print("Verified slow frames, lost delivery vs lost replies, blocked controls and separate demo movement and strike.")
local blocked = execute({ immobile = true })
assert(count(blocked, "movement", "fail", "Server") == 4)
local noClient = execute({ ignorePlayer = 2 })
assert(count(noClient, "lobby", "fail") == 1)
local different = execute(nil, { checks = table.clone(Protocol.checks) })
assert(count(different, "reconnect", "unavailable") == 1 and count(different, "reconnect", "pass") == 3)
assert(count(different, "rewards", "pass", "Replacement") == 1)
local matching = execute({ sameAccount = true }, { checks = table.clone(Protocol.checks) })
verify(matching)
assert(count(matching, "reconnect", "pass") == 4)
local wrongSeat = execute({ wrongSeat = true }, { checks = { "progression", "reconnect", "rewards" } })
assert(count(wrongSeat, "reconnect", "fail", "Replacement") == 1)
assert(count(wrongSeat, "rewards", "fail", "Replacement") == 1)
print(
    "Verified blocked leave, missing frame counters, blocked virtual input, immobility, missing client and replacement identity."
)

local missing = execute(nil, { mode = "instrumented", checks = { "inventory" } })
assert(count(missing, "inventory", "unavailable") == 5)
local actual = execute({
    adapter = function(name, phase, context)
        assert(context.seed == 37)
        if name == "AgentHarnessScenarioClient" then
            assert(context.player and context.slot and context.key("E") and not context.key("Invalid"))
        else
            assert(name == "AgentHarnessScenario" and #context.roster == 4)
            if phase == "leave" then
                assert(context.departed and #context.players == 3)
            end
        end
        return true, "check " .. phase, "observed"
    end,
}, { mode = "instrumented" })
verify(actual)
local slow = execute({
    adapter = function(name, _, _, tick)
        if name == "AgentHarnessScenario" then
            tick(20)
        end
        return true, "result", "observed"
    end,
}, { mode = "instrumented", checks = { "combat" }, durationSeconds = 15 })
assert(count(slow, "combat", "fail", "Server") == 1)
print("Verified missing and available adapters, restricted input helper and test deadline.")

local published = studio({ published = true })
published.click(enable)
published.click("Stage four-player Signal Relay")
assert(not published.bridge() and published.launches == 0 and not published.scripts())
local pending = studio()
pending.click(enable)
assert(pending.invoke("stage", string.rep("a", 2049)).state == "error")
local bad = table.clone(default)
bad.code = "should not run"
assert(pending.invoke("stage", bad).state == "error")
assert(pending.invoke("stage", default).state == "staged")
pending.click("Discard staged request")
assert(pending.invoke("status", default.id).state == "cancelled" and pending.launches == 0)
pending.click("Disable local bridge")
assert(not pending.bridge())
assert(execute({ stop = true }).state == "cancelled")
local refused, _, deniedEdit = execute({ denyEdit = true })
assert(refused.state == "error" and deniedEdit.launches == 0 and not deniedEdit.scripts())
local occupied, _, collision = execute({ occupied = true })
local server, client = collision.scripts()
assert(occupied.state == "error" and collision.launches == 0 and not server and client.Source == "owned by game")
local changed, _, foreign = execute({ stop = true, changed = true })
assert(changed.state == "error" and foreign.scripts().Source == "changed during test")
if require("@lune/process").args[1] == "--handoff" then
    local serde = require("@lune/serde")
    for _, result in ipairs({ fault, corrected, eight, noLeave, denied, different, actual }) do
        print("REPORT " .. serde.encode("json", result))
    end
end
print(
    "Verified idle bridge, refusal on published IDs, explicit approval, cancellation and preservation of changed or existing source."
)
