-- Shared, closed request vocabulary. No source, object paths or arbitrary callbacks.
local Protocol = {}
Protocol.schema = "agent-harness.playtest/1"
Protocol.checks = {
    "lobby",
    "matchmaking",
    "movement",
    "combat",
    "inventory",
    "progression",
    "leave",
    "reconnect",
    "rewards",
    "profile",
}
Protocol.maxBytes = 48 * 1024
local fields = {
    schema = true,
    id = true,
    mode = true,
    players = true,
    checks = true,
    seed = true,
    durationSeconds = true,
    demoFault = true,
    baselineId = true,
}

function Protocol.validId(value)
    return type(value) == "string" and #value >= 1 and #value <= 64 and not value:find("[^A-Za-z0-9_%-]")
end

function Protocol.integer(value, low, high)
    return type(value) == "number" and value >= low and value <= high and value % 1 == 0
end

function Protocol.validate(r)
    if type(r) ~= "table" or r.schema ~= Protocol.schema or not Protocol.validId(r.id) then
        return false, "Invalid request identity."
    end
    for k in pairs(r) do
        if not fields[k] then
            return false, "Unexpected request field."
        end
    end
    if r.baselineId ~= nil and (not Protocol.validId(r.baselineId) or r.baselineId == r.id) then
        return false, "Use a different run for the baseline."
    end
    if r.mode ~= "demo" and r.mode ~= "instrumented" then
        return false, "Unknown scenario."
    end
    if type(r.demoFault) ~= "boolean" or (r.mode ~= "demo" and r.demoFault) then
        return false, "Invalid demo option."
    end
    if
        not Protocol.integer(r.players, 1, 8)
        or not Protocol.integer(r.seed, 1, 2147483647)
        or not Protocol.integer(r.durationSeconds, 15, 180)
    then
        return false, "Check the player count, seed and timeout."
    end
    local checks = r.checks
    if type(checks) ~= "table" or #checks < 1 or #checks > #Protocol.checks then
        return false, "Choose at least one check."
    end
    local seen = {}
    for k, v in pairs(checks) do
        if
            not Protocol.integer(k, 1, #checks)
            or type(v) ~= "string"
            or not table.find(Protocol.checks, v)
            or seen[v]
        then
            return false, "Checks must be unique named actions."
        end
        seen[v] = true
    end
    for i = 1, #checks do
        if checks[i] == nil then
            return false, "Missing check."
        end
    end
    if (seen.leave or seen.reconnect) and r.players < 2 then
        return false, "Leaving needs two or more players."
    end
    if seen.reconnect and r.players == 8 then
        return false, "Reserve a client slot for a replacement."
    end
    return true
end

function Protocol.message(id, state, detail)
    return { schema = Protocol.schema, id = id, state = state, detail = detail }
end

function Protocol.text(value)
    if type(value) ~= "string" then
        return "No detail provided"
    end
    -- Avoid splitting UTF-8 bytes when limiting text provided by an adapter.
    if not utf8.len(value) then
        return "Invalid text"
    end
    return value:gsub("%c", " "):sub(1, (utf8.offset(value, 113) or (#value + 1)) - 1)
end

function Protocol.newReport(request)
    local r = Protocol.message(request.id, "complete", "Test finished. Review each result.")
    r.request, r.assertions, r.samples, r.limitations = request, {}, {}, {}
    r.elapsedMs = 0
    return r
end

function Protocol.note(report, detail)
    local text = Protocol.text(detail)
    if #report.limitations < 18 and not table.find(report.limitations, text) then
        table.insert(report.limitations, text)
    end
end

function Protocol.add(report, check, actor, result, expected, observed, ms)
    assert(table.find(Protocol.checks, check), "Unknown check")
    assert(result == "pass" or result == "fail" or result == "unavailable", "Invalid result")
    assert(#report.assertions < 96, "Too many assertions")
    table.insert(report.assertions, {
        check = check,
        actor = actor,
        result = result,
        expected = Protocol.text(expected),
        observed = Protocol.text(observed),
        ms = ms,
    })
end

-- The editor exposes only queue, status and bounded report operations. A stage
-- request has no route to launch a test, approve a correction or evaluate code.
function Protocol.newQueue()
    local entries, ids = {}, {}
    local queue = {}
    function queue.stage(request)
        local valid, problem = Protocol.validate(request)
        local id = type(request) == "table" and Protocol.validId(request.id) and request.id or "invalid"
        if not valid then
            return Protocol.message(id, "error", problem)
        end
        if queue.active or entries[id] then
            return Protocol.message(id, "error", "Review the active test or choose a fresh ID.")
        end
        if #ids >= 8 then
            entries[table.remove(ids, 1)] = nil
        end
        table.insert(ids, id)
        entries[id] = Protocol.message(id, "staged", "Review in the Studio playtest panel.")
        queue.active = request
        return entries[id]
    end
    function queue.read(id, full)
        if not Protocol.validId(id) then
            return Protocol.message("invalid", "error", "Invalid test ID.")
        end
        local item = entries[id]
        if not item then
            return Protocol.message(id, "missing", "No such run in this Studio session.")
        end
        return full and item or Protocol.message(id, item.state, item.detail)
    end
    function queue.start(id)
        assert(queue.active and queue.active.id == id and entries[id].state == "staged", "Not staged")
        entries[id] = Protocol.message(id, "running", "Running in Studio. Use Studio Stop to interrupt.")
    end
    function queue.finish(id, result)
        assert(queue.active and queue.active.id == id and result.id == id and result.schema == Protocol.schema)
        assert(
            result.state == "cancelled"
                or result.state == "error"
                or (result.state == "complete" and entries[id].state == "running")
        )
        entries[id], queue.active = result, nil
    end
    return queue
end
return Protocol
