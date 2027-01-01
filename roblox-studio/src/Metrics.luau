-- Stats are sampled locally. Never read internal performance counters.
local Metrics = {}
local counters = {
    {
        "memory",
        "MB",
        function(stats)
            return stats:GetTotalMemoryUsageMb()
        end,
    },
    {
        "luaHeap",
        "MB",
        function(stats)
            if stats.MemoryTrackingEnabled then
                return stats:GetMemoryUsageMbForTag(Enum.DeveloperMemoryTag.LuaHeap)
            end
        end,
    },
    {
        "instances",
        "count",
        function(stats)
            return stats.InstanceCount
        end,
    },
    {
        "received",
        "KB/s",
        function(stats)
            return stats.DataReceiveKbps
        end,
    },
    {
        "sent",
        "KB/s",
        function(stats)
            return stats.DataSendKbps
        end,
    },
    {
        "physicsReceived",
        "KB/s",
        function(stats)
            return stats.PhysicsReceiveKbps
        end,
    },
    {
        "physicsSent",
        "KB/s",
        function(stats)
            return stats.PhysicsSendKbps
        end,
    },
    {
        "moving",
        "count",
        function(stats)
            return stats.MovingPrimitivesCount
        end,
    },
    {
        "physics",
        "ms",
        function(stats)
            return stats.PhysicsStepTime * 1000
        end,
    },
    {
        "scheduler",
        "ms",
        function(stats)
            return stats.HeartbeatTime * 1000
        end,
        "server",
    },
    {
        "frame",
        "ms",
        function(stats)
            return stats.FrameTime * 1000
        end,
        "client",
    },
    {
        "drawCalls",
        "count",
        function(stats)
            return stats.SceneDrawcallCount
        end,
        "client",
    },
    {
        "triangles",
        "count",
        function(stats)
            return stats.SceneTriangleCount
        end,
        "client",
    },
}
local function available(spec, client)
    return not spec[4] or spec[4] == (client and "client" or "server")
end
local function round(x)
    return math.floor(x * 1000 + 0.5) / 1000
end
local function finite(v)
    return type(v) == "number" and v >= 0 and v <= 1e12
end
function Metrics.new(enabled, client)
    local rows = {}
    local profile = {}
    function profile:add(metric, unit, value)
        if not enabled or not finite(value) then
            return
        end
        local row = rows[metric] or { metric = metric, unit = unit, total = 0, peak = 0, count = 0 }
        row.peak = math.max(row.peak, value)
        row.total += value
        row.count += 1
        rows[metric] = row
    end
    function profile:sample(stats)
        if not enabled then
            return
        end
        for _, spec in ipairs(counters) do
            if available(spec, client) then
                local ok, value = pcall(spec[3], stats)
                if ok and (spec[1] ~= "frame" or value ~= 0) then
                    self:add(spec[1], spec[2], value)
                end
            end
        end
    end
    function profile:measure(label, fn)
        -- Callback wall time includes yields. It is not CPU self time.
        if not enabled then
            return fn()
        end
        local start = os.clock()
        local values = table.pack(pcall(fn))
        self:add("phase." .. label, "ms", (os.clock() - start) * 1000)
        if not values[1] then
            error("Instrumented callback failed", 0)
        end
        return table.unpack(values, 2, values.n)
    end
    function profile:export()
        local out = {}
        for name, row in pairs(rows) do
            table.insert(out, {
                metric = name,
                unit = row.unit,
                count = row.count,
                average = round(row.total / row.count),
                peak = round(row.peak),
            })
        end
        table.sort(out, function(a, b)
            return a.metric < b.metric
        end)
        return out
    end
    return profile
end

-- Remote payloads are untrusted, including those from Studio clients.
function Metrics.collect(payload, actor, client, checks)
    if type(payload) ~= "table" or #payload > 20 then
        return nil
    end
    local allowed, seen, output, missing = {}, {}, {}, {}
    for _, spec in ipairs(counters) do
        if available(spec, client) then
            allowed[spec[1]] = spec[2]
        end
    end
    for _, check in ipairs(checks) do
        allowed["phase." .. check] = "ms"
    end
    for _, row in ipairs(payload) do
        if
            type(row) ~= "table"
            or type(row.metric) ~= "string"
            or not allowed[row.metric]
            or seen[row.metric]
            or row.unit ~= allowed[row.metric]
            or not finite(row.average)
            or not finite(row.peak)
            or row.average > row.peak
            or not finite(row.count)
            or row.count % 1 ~= 0
            or row.count < 1
            or row.count > 10000
        then
            return nil
        end
        seen[row.metric] = true
        table.insert(output, {
            actor = actor,
            metric = row.metric,
            unit = row.unit,
            average = row.average,
            peak = row.peak,
            count = row.count,
        })
    end
    for _, spec in ipairs(counters) do
        if allowed[spec[1]] and not seen[spec[1]] then
            table.insert(missing, spec[1])
        end
    end
    return output, missing
end
return Metrics
