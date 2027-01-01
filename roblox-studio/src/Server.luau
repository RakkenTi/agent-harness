local Run = game:GetService("RunService")
if not Run:IsStudio() or not Run:IsServer() then
    return
end
local StudioTest = game:GetService("StudioTestService")
local ok, args = pcall(function()
    return StudioTest:GetTestArgs()
end)
if
    not ok
    or type(args) ~= "table"
    or type(args.session) ~= "string"
    or args.session ~= script:GetAttribute("Session")
    or not Protocol.validate(args.request)
then
    return
end
local request = args.request
local Players = game:GetService("Players")
local storage = game:GetService("ReplicatedStorage")
local Http = game:GetService("HttpService")
local stats = game:GetService("Stats")
local started = os.clock()
local report = Protocol.newReport(request)
local finished = false
local wanted = {}
for _, key in ipairs(request.checks) do
    wanted[key] = true
end
local phase = "lobby"
local function elapsed()
    return math.floor((os.clock() - started) * 1000)
end
local function record(check, actor, result, expected, observed)
    if not finished then
        Protocol.add(report, check, actor, result, expected, observed, elapsed())
    end
end
local function finish()
    if finished then
        return
    end
    finished = true
    report.elapsedMs = elapsed()
    local encoded, payload = pcall(function()
        return Http:JSONEncode(report)
    end)
    if not encoded or #payload > Protocol.maxBytes then
        payload = Http:JSONEncode(
            Protocol.message(request.id, "error", "Result exceeded the reporting limit. Rerun fewer checks.")
        )
    end
    StudioTest:EndTest(payload)
end
local function waitFor(predicate, seconds)
    local untilTime = os.clock() + seconds
    repeat
        if finished then
            return false
        end
        if predicate() then
            return true
        end
        task.wait(0.05)
    until os.clock() >= untilTime
    return not finished and predicate()
end

-- A yielding game adapter cannot block the watchdog from reporting the active step.
task.delay(request.durationSeconds, function()
    if finished then
        return
    end
    record(phase, "Server", "fail", "Finish before timeout", "Timed out during " .. phase)
    finish()
end)

local function execute()
    local demo = request.mode == "demo"
    local profile = Metrics.new(wanted.profile, false)
    local remote = Instance.new("RemoteEvent")
    remote.Name = "AgentHarnessBus_" .. args.session
    remote:SetAttribute("Profile", wanted.profile == true)
    remote:SetAttribute("Demo", demo)
    remote:SetAttribute("Progression", wanted.progression == true)
    remote:SetAttribute("Warmup", demo and (wanted.movement == true or wanted.combat == true))
    local ready, departed, pending = {}, {}, {}
    local roster, roles, live = {}, {}, {}
    local serial = 0
    Players.PlayerRemoving:Connect(function(p)
        departed[p] = true
    end)
    remote.OnServerEvent:Connect(function(p, id, result, expected, observed, action)
        if finished or p.Parent ~= Players then
            return
        end
        if id == 0 and result == "ready" then
            ready[p] = true
            return
        end
        local entry = pending[p]
        if not entry or id ~= entry.id or entry.done then
            return
        end
        if result == "received" then
            entry.received = true
            return
        end
        if entry.phase == "profile" then
            local rows, missing = Metrics.collect(result, roles[p], true, Protocol.checks)
            if not rows then
                return
            end
            entry.rows, entry.missing = rows, missing
        else
            if result ~= "pass" and result ~= "fail" and result ~= "unavailable" then
                return
            end
            if type(expected) ~= "string" or type(observed) ~= "string" or #expected > 384 or #observed > 384 then
                return
            end
            if action ~= nil then
                -- Only a matching demo cue can invoke a local alternate action.
                -- Its key assertion stays unavailable even if gameplay passes.
                if
                    not demo
                    or result ~= "unavailable"
                    or not (
                        (entry.phase == "movement" and action == "walk")
                        or (entry.phase == "combat" and action == "strike")
                    )
                then
                    return
                end
                entry.action = action
            end
            entry.result, entry.expected, entry.observed = result, expected, observed
        end
        entry.done = true
    end)
    remote.Parent = storage
    local lastSample = -1
    if wanted.profile then
        Run.Heartbeat:Connect(function()
            if not finished and os.clock() - lastSample >= 0.25 then
                lastSample = os.clock()
                profile:sample(stats)
            end
        end)
        Protocol.note(
            report,
            "Phase spans include waits. Use Studio MicroProfiler or Script Profiler for CPU attribution."
        )
        Protocol.note(
            report,
            "Traffic totals include all network data. GPU timings and per-instance replication costs are unavailable."
        )
    end

    local function send(group, key, spawnPoints)
        if finished then
            return {}
        end
        serial += 1
        pending = {}
        -- A cold multi-client launch can stall a frame for several seconds.
        -- Allow the full round trip, while keeping the scenario watchdog in charge.
        local timeout = if key == "movement" or key == "combat" then 22 else 15
        local expires = workspace:GetServerTimeNow()
            + math.min(timeout, request.durationSeconds - (os.clock() - started))
        for _, p in ipairs(group) do
            if p.Parent ~= Players then
                continue
            end
            pending[p] = { id = serial, phase = key }
            local slot = table.find(roster, p) or request.players
            remote:FireClient(p, serial, key, slot, request.seed, expires, spawnPoints and spawnPoints[slot])
        end
        waitFor(function()
            for p, entry in pairs(pending) do
                if not entry.done and not departed[p] then
                    return false
                end
            end
            return true
        end, timeout)
        local delivered = pending
        pending = {}
        if key ~= "profile" then
            for _, p in ipairs(group) do
                local entry = delivered[p]
                if entry and entry.done then
                    record(key, roles[p], entry.result, entry.expected, entry.observed)
                elseif key ~= "leave" or not departed[p] then
                    local why = if entry and entry.received
                        then "Client acknowledged but did not finish"
                        else "No client acknowledgement"
                    record(key, roles[p], "fail", "Receive a client reply", why .. " within " .. timeout .. " s")
                end
            end
        end
        return delivered
    end

    local function collect(actor, rows, missing)
        if not rows or #rows == 0 then
            record("profile", actor, "unavailable", "Local performance samples", "No usable counters received")
            return
        end
        for _, row in ipairs(rows) do
            table.insert(report.samples, row)
        end
        record(
            "profile",
            actor,
            #missing == 0 and "pass" or "unavailable",
            "Available local metrics",
            #missing == 0 and (#rows .. " counters and spans") or ("Missing " .. table.concat(missing, ", "))
        )
    end
    local function collectClients(group)
        local replies = send(group, "profile")
        for _, p in ipairs(group) do
            local reply = replies[p]
            collect(roles[p], reply and reply.rows, reply and reply.missing)
        end
    end
    local function checkServer(key, passed, expected, observed)
        record(key, "Server", passed and "pass" or "fail", expected, observed)
    end

    local allReady = waitFor(function()
        local players = Players:GetPlayers()
        if #players ~= request.players then
            return false
        end
        for _, p in ipairs(players) do
            if not ready[p] then
                return false
            end
        end
        return true
    end, math.min(60, request.durationSeconds * 0.65))
    if not allReady then
        local count = 0
        for _, p in ipairs(Players:GetPlayers()) do
            if ready[p] then
                count += 1
            end
        end
        checkServer("lobby", false, request.players .. " clients ready", count .. " acknowledged the test")
        return
    end
    remote:SetAttribute("Warmup", false)
    roster = Players:GetPlayers()
    table.sort(roster, function(a, b)
        return a.UserId < b.UserId
    end)
    live = table.clone(roster)
    for i, p in ipairs(roster) do
        roles[p] = "P" .. i
    end
    local ledger, arena, targets = nil, nil, {}
    local spawnPoints
    local removed, replacement
    local function adapter(key)
        local module = game:GetService("ServerStorage"):FindFirstChild("AgentHarnessScenario")
        if not module or not module:IsA("ModuleScript") then
            record(key, "Server", "unavailable", "Server instrumentation", "Missing AgentHarnessScenario")
            return
        end
        local success, passed, expected, observed = pcall(function()
            local logic = require(module)
            return profile:measure(key, function()
                return logic.run(key, {
                    players = table.clone(live),
                    roster = table.clone(roster),
                    departed = removed,
                    replacement = replacement,
                    seed = request.seed,
                })
            end)
        end)
        if not success then
            checkServer(key, false, "Server step returns normally", "Adapter failed. Inspect Studio Output.")
        elseif type(passed) ~= "boolean" or type(expected) ~= "string" or type(observed) ~= "string" then
            record(
                key,
                "Server",
                "unavailable",
                "Server instrumentation",
                "Return a boolean and two descriptions for this check"
            )
        else
            checkServer(key, passed, expected, observed)
        end
    end
    -- Everything in Signal Relay belongs to this test's server DataModel.
    local function block(name, size, point, color)
        local part = Instance.new("Part")
        part.Name = name
        part.Size = size
        part.Position = point
        part.Color = color
        part.Anchored = true
        part.Parent = arena
        return part
    end
    local function body(player)
        return player.Character and player.Character:FindFirstChild("HumanoidRootPart")
    end
    if demo then
        ledger = Demo.new(#roster, request.seed, request.demoFault)
        arena = Instance.new("Folder")
        arena.Name = "SignalRelay"
        arena.Parent = workspace
        block("Relay deck", Vector3.new(112, 2, 68), Vector3.new(0, 55, 0), Color3.fromRGB(23, 38, 61))
        for i, p in ipairs(roster) do
            assert(ledger:join(i))
            local tint = ledger.slots[i].team == "Amber" and Color3.fromRGB(255, 174, 73)
                or Color3.fromRGB(75, 224, 205)
            local x = (i - (#roster + 1) / 2) * 11
            block("Lane " .. i, Vector3.new(9, 0.2, 45), Vector3.new(x, 56, 0), tint)
            local orb = block("Signal " .. i, Vector3.new(4, 4, 4), Vector3.new(x, 59, -15), tint)
            orb.Shape, orb.Material = Enum.PartType.Ball, Enum.Material.Neon
            orb:SetAttribute("Health", 2)
            targets[i] = orb
        end
        local spawned = waitFor(function()
            for _, p in ipairs(roster) do
                if not body(p) then
                    return false
                end
            end
            return true
        end, 15)
        if not spawned then
            checkServer("lobby", false, "All characters spawned", "A character has no HumanoidRootPart")
            return
        end
        spawnPoints = {}
        for i, p in ipairs(roster) do
            local start = CFrame.new(targets[i].Position.X, 60, 12)
            p.Character:PivotTo(start)
            spawnPoints[i] = start.Position
        end
        task.wait(0.75)
        if wanted.lobby then
            checkServer("lobby", true, "Every slot joins", #roster .. " clients ready")
        end
        assert(ledger:start())
        if wanted.matchmaking then
            local amber = 0
            for _, slot in ipairs(ledger.slots) do
                if slot.team == "Amber" then
                    amber += 1
                end
            end
            checkServer(
                "matchmaking",
                math.abs(2 * amber - #roster) <= 1,
                "Teams differ by at most one",
                amber .. " Amber and " .. (#roster - amber) .. " Jet"
            )
        end
    else
        for _, key in ipairs({ "lobby", "matchmaking" }) do
            if wanted[key] then
                phase = key
                send(live, key)
                adapter(key)
            end
        end
    end

    for _, key in ipairs({ "movement", "combat", "inventory", "progression" }) do
        if not wanted[key] then
            continue
        end
        phase = key
        if not demo then
            send(live, key)
            adapter(key)
            continue
        end
        local startPoints = {}
        for i, p in ipairs(roster) do
            if key == "movement" then
                startPoints[i] = body(p) and body(p).Position
            elseif key == "inventory" or key == "progression" then
                profile:measure(key, function()
                    assert(ledger:step(i, key))
                    p:SetAttribute(
                        key == "inventory" and "RelayCells" or "RelayXP",
                        key == "inventory" and ledger.slots[i].cells or ledger.slots[i].xp
                    )
                end)
            end
        end
        local responses = send(live, key, spawnPoints)
        spawnPoints = nil
        if key == "movement" then
            -- Physics snapshots can arrive after a RemoteEvent reply.
            waitFor(function()
                for i, p in ipairs(roster) do
                    local response = responses[p]
                    if response and (response.result == "pass" or response.action == "walk") then
                        local delta = body(p) and startPoints[i] and (body(p).Position - startPoints[i])
                        if not delta or Vector3.new(delta.X, 0, delta.Z).Magnitude < 1 then
                            return false
                        end
                    end
                end
                return true
            end, 3)
        end
        for i, p in ipairs(roster) do
            local response = responses[p]
            if not response or (response.result ~= "pass" and not response.action) then
                continue
            end
            if key == "movement" then
                local delta = body(p) and startPoints[i] and (body(p).Position - startPoints[i])
                local distance = delta and Vector3.new(delta.X, 0, delta.Z).Magnitude or 0
                checkServer(
                    key,
                    distance >= 1,
                    roles[p] .. (response.action and " demo walk" or " W") .. " moves at least 1 stud",
                    string.format("%.2f studs", distance)
                )
            elseif key == "combat" then
                local orb = targets[i]
                profile:measure(key, function()
                    if body(p) and (body(p).Position - orb.Position).Magnitude <= 40 and ledger:step(i, key) then
                        orb:SetAttribute("Health", orb:GetAttribute("Health") - 1)
                        orb.Color = Color3.fromRGB(255, 93, 102)
                    end
                end)
                checkServer(
                    key,
                    orb:GetAttribute("Health") == 1,
                    roles[p] .. (response.action and " demo strike" or " F") .. " lands one hit",
                    "Target HP " .. orb:GetAttribute("Health")
                )
            end
        end
    end

    if wanted.leave or wanted.reconnect then
        phase = "leave"
        local last = roster[#roster]
        -- Snapshot the leaving client now, but only publish that sample if
        -- it leaves. A blocked leave is profiled with the remaining clients.
        local snapshot = wanted.profile and send({ last }, "profile")[last]
        local response = send({ last }, "leave")[last]
        if not response or response.result ~= "unavailable" then
            local left = waitFor(function()
                return departed[last] and last.Parent ~= Players
            end, 8)
            checkServer(
                "leave",
                left,
                "Final player disconnects",
                left and "PlayerRemoving observed" or "No disconnection"
            )
            if left then
                removed = last
                table.remove(live)
                if wanted.profile then
                    collect(roles[last], snapshot and snapshot.rows, snapshot and snapshot.missing)
                end
                if demo then
                    assert(ledger:step(#roster, "leave"))
                else
                    adapter("leave")
                end
            end
        end
    end
    if wanted.reconnect then
        phase = "reconnect"
        if not removed then
            record(phase, "Server", "unavailable", "A vacant seat", "Leave did not complete")
        else
            local admitted = pcall(function()
                StudioTest:AddPlayers(1)
            end)
            local joined = admitted
                and waitFor(function()
                    for _, p in ipairs(Players:GetPlayers()) do
                        if ready[p] and not roles[p] then
                            replacement = p
                            return true
                        end
                    end
                    return false
                end, 25)
            if joined then
                roles[replacement] = "Replacement"
                table.insert(live, replacement)
                checkServer(
                    phase,
                    #live == request.players,
                    "Vacant seat accepts one client",
                    #live .. " active players"
                )
                if replacement.UserId ~= removed.UserId then
                    record(
                        phase,
                        "Server",
                        "unavailable",
                        "Same-account reconnect",
                        "Studio supplied a different player. Only slot recovery was tested."
                    )
                else
                    checkServer(phase, true, "Same-account reconnect", "Matching user ID observed")
                end
                if demo then
                    local before = ledger.slots[#roster].xp
                    checkServer(
                        phase,
                        ledger:resume(#roster) and ledger.slots[#roster].xp == before,
                        "Restore progress in spectator seat",
                        "Retained " .. before .. " XP"
                    )
                    -- The seat displays the demo score. No account data is transferred.
                    local seat = ledger.slots[#roster]
                    replacement:SetAttribute("RelaySpectator", seat.spectator)
                    replacement:SetAttribute("RelaySeatXP", seat.xp)
                    send({ replacement }, phase)
                else
                    send({ replacement }, phase)
                    adapter(phase)
                end
            else
                record(
                    phase,
                    "Server",
                    admitted and "fail" or "unavailable",
                    "Replacement ready",
                    admitted and "No client within 25 seconds" or "Studio could not add a client"
                )
            end
        end
    end
    if wanted.rewards then
        phase = "rewards"
        if (wanted.leave or wanted.reconnect) and not removed then
            record(phase, "Server", "unavailable", "Settle after a departure", "Leave did not complete")
        elseif demo then
            profile:measure(phase, function()
                ledger:settle()
            end)
            local observers = {}
            for i, p in ipairs(roster) do
                local coins = ledger.slots[i].coins
                local expected = p == removed and 0 or 10
                checkServer(
                    phase,
                    coins == expected,
                    roles[p] .. " receives " .. expected .. " after duplicate settlement",
                    coins .. " coins"
                )
                if p ~= removed and p.Parent == Players then
                    p:SetAttribute("RelayCoins", coins)
                    table.insert(observers, p)
                end
            end
            if replacement then
                replacement:SetAttribute("RelayCoins", ledger.slots[#roster].coins)
                table.insert(observers, replacement)
            end
            send(observers, phase)
        else
            send(live, phase)
            adapter(phase)
        end
    end
    if wanted.profile then
        phase = "profile"
        task.wait(1.5)
        collectClients(live)
        profile:sample(stats)
        collect("Server", Metrics.collect(profile:export(), "Server", false, Protocol.checks))
    end
    for _, p in ipairs(roster) do
        if departed[p] and p ~= removed then
            checkServer("lobby", false, "No unexpected departures", roles[p] .. " left early")
        end
    end
end

local success = pcall(execute)
if not success and not finished then
    record(phase, "Server", "fail", "Scenario runs without errors", "Interrupted server step. Check Studio Output.")
end
finish()
