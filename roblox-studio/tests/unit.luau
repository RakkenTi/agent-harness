-- Run with "lune run roblox-studio/tests/unit" from the public repository.
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local Protocol = require("../src/Protocol")
local Demo = require("../src/Demo")
local Metrics = require("../src/Metrics")

local pluginText = fs.readFile("roblox-studio/AgentHarnessPlaytests.lua")
local server = assert(pluginText:match("local serverSource = %[%=+%[(.-)%]%=+%]"))
local client = assert(pluginText:match("local clientSource = %[%=+%[(.-)%]%=+%]"))
for _, code in ipairs({ pluginText, server, client }) do
    assert(#luau.compile(code) > 0)
end
print("Compiled plugin and both embedded runners.")
local standard = {
    schema = Protocol.schema,
    id = "test_1",
    mode = "demo",
    players = 4,
    seed = 37,
    durationSeconds = 75,
    checks = table.clone(Protocol.checks),
    demoFault = false,
}
assert(Protocol.validate(standard))
for _, fields in ipairs({
    { id = "../test" },
    { id = string.rep("Z", 65) },
    { baselineId = "test_1" },
    { seed = 0 },
    { durationSeconds = 181 },
    { players = 1 },
    { players = 8 },
    { players = 4.5 },
    { checks = {} },
    { checks = { "leave", "leave" } },
    { checks = { "evil" } },
    { mode = "instrumented", demoFault = true },
    { source = "ignored" },
    { checks = { foo = true } },
    { checks = { true } },
}) do
    local bad = table.clone(standard)
    for k, v in pairs(fields) do
        bad[k] = v
    end
    assert(not Protocol.validate(bad))
end
local queue = Protocol.newQueue()
assert(queue.stage(standard).state == "staged")
assert(queue.read("test_1").state == "staged")
assert(queue.stage(standard).state == "error")
assert(not pcall(queue.start, "test_2"))
queue.start("test_1")
local report = Protocol.newReport(standard)
Protocol.add(report, "leave", "Server", "pass", "Leave", "Disconnected", 100)
queue.finish("test_1", report)
assert(queue.read("test_1", true).request.players == 4 and not queue.read("test_1", false).request)
assert(queue.stage(standard).state == "error")
assert(utf8.len(Protocol.text(string.rep("Đ", 130))) == 112)
assert(Protocol.text("\nhello\tworld") == " hello world")
for i = 2, 10 do
    local nextPlan = table.clone(standard)
    nextPlan.id = "test_" .. i
    assert(queue.stage(nextPlan).state == "staged")
    queue.finish(nextPlan.id, Protocol.message(nextPlan.id, "cancelled", "Declined"))
end
assert(queue.read("test_1").state == "missing")
print("Verified request bounds, bridge queue, terminal states, retention and UTF-8 limits.")

for count = 2, 8 do
    for _, fault in ipairs({ true, false }) do
        local ledger = Demo.new(count, 37, fault)
        assert(not ledger:start())
        for i = 1, count do
            assert(ledger:join(i) and not ledger:join(i))
        end
        assert(ledger:start())
        for i = 1, count do
            for _, key in ipairs({ "inventory", "combat", "progression" }) do
                assert(ledger:step(i, key))
            end
        end
        assert(ledger:step(count, "leave") and not ledger:step(count, "combat"))
        assert(ledger:resume(count) and not ledger:resume(count))
        ledger:settle()
        for i, slot in ipairs(ledger.slots) do
            assert(slot.hits == 1 and slot.cells == 1 and slot.xp == 25)
            assert(slot.coins == (i == count and 0 or fault and 20 or 10))
        end
    end
end
print("Signal Relay worked for 2–8 slots, including duplicate, corrected and spectator payouts.")

local metrics = Metrics.new(true, true)
local stats = {
    InstanceCount = 300,
    PhysicsReceiveKbps = 3,
    PhysicsSendKbps = 2,
    MovingPrimitivesCount = 40,
    DataReceiveKbps = 10,
    DataSendKbps = 4,
    PhysicsStepTime = 0.003,
    FrameTime = 0.02,
    SceneDrawcallCount = 32,
    SceneTriangleCount = 4000,
    HeartbeatTime = 0.002,
    GetTotalMemoryUsageMb = function()
        return 220
    end,
}
metrics:sample(stats)
stats.FrameTime = 0.01
metrics:sample(stats)
local a, b = metrics:measure("combat", function()
    return 2, 3
end)
assert(a == 2 and b == 3)
local rows, missing = Metrics.collect(metrics:export(), "P1", true, Protocol.checks)
assert(#rows == 12 and #missing == 1 and missing[1] == "luaHeap")
local frames = false
for _, sample in ipairs(rows) do
    if sample.metric == "frame" then
        assert(sample.average == 15 and sample.peak == 20 and sample.unit == "ms")
        frames = true
    end
end
assert(frames)
local empty = Metrics.new(true, false)
empty:sample({})
local emptyRows, absent = Metrics.collect(empty:export(), "Server", false, {})
assert(#emptyRows == 0 and #absent == 10)
for key, value in pairs({ metric = "unknown", count = -1, peak = 0 / 0, unit = "wrong" }) do
    local invalid = metrics:export()
    invalid[1][key] = value
    assert(not Metrics.collect(invalid, "P1", true, Protocol.checks))
end
print("Verified metric units, means, peaks, missing counters and malformed sample refusal.")
