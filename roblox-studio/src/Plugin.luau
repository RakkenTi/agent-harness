-- Only this Studio plugin can approve a run. The editor bridge can stage and read.
local Run = game:GetService("RunService")
if not plugin or not Run:IsStudio() or Run:IsRunning() then
    return
end
local Http = game:GetService("HttpService")
local History = game:GetService("ChangeHistoryService")
local ServerStorage = game:GetService("ServerStorage")
local studioOK, StudioTest = pcall(function()
    return game:GetService("StudioTestService")
end)
local queue = Protocol.newQueue()
local current, bridge, lastDemo
local running, unloaded = false, false
local owned = {}
local bridgeName = "AgentHarnessPlaytestsV1"

local toolbar = plugin:CreateToolbar("Agent Harness")
local toggle = toolbar:CreateButton("AgentHarnessPlaytests", "Review local multiplayer tests", "", "Playtests")
-- A fresh layout ID avoids restoring the old short right-hand dock on upgrade.
-- This is independent of the stable V1 local handoff endpoint.
local dock = plugin:CreateDockWidgetPluginGuiAsync(
    "AgentHarnessPlaytestsPanel2",
    DockWidgetPluginGuiInfo.new(Enum.InitialDockState.Float, false, false, 480, 720, 360, 420)
)
dock.Title = "Agent Harness • Playtests"
toggle.Click:Connect(function()
    dock.Enabled = not dock.Enabled
end)
dock:GetPropertyChangedSignal("Enabled"):Connect(function()
    toggle:SetActive(dock.Enabled)
end)

local surface = Instance.new("ScrollingFrame")
surface.Size = UDim2.fromScale(1, 1)
surface.CanvasSize = UDim2.new()
surface.AutomaticCanvasSize = Enum.AutomaticSize.Y
surface.BackgroundColor3 = Color3.fromRGB(21, 25, 33)
surface.BorderSizePixel = 0
surface.ScrollBarThickness = 6
surface.Parent = dock
local layout = Instance.new("UIListLayout")
layout.SortOrder = Enum.SortOrder.LayoutOrder
layout.Padding = UDim.new(0, 8)
layout.Parent = surface
local margin = Instance.new("UIPadding")
margin.PaddingLeft, margin.PaddingRight = UDim.new(0, 12), UDim.new(0, 16)
margin.PaddingTop, margin.PaddingBottom = UDim.new(0, 14), UDim.new(0, 14)
margin.Parent = surface
local order = 0
local function item(class, text, height)
    order += 1
    local view = Instance.new(class)
    view.LayoutOrder = order
    view.BorderSizePixel = 0
    view.BackgroundColor3 = Color3.fromRGB(42, 51, 66)
    view.TextColor3 = Color3.fromRGB(228, 235, 244)
    view.Font = Enum.Font.Gotham
    view.TextSize = 14
    view.TextWrapped = true
    view.RichText = false
    view.Text = text
    view.Size = UDim2.new(1, 0, 0, height or 24)
    if class == "TextLabel" then
        view.AutomaticSize = Enum.AutomaticSize.Y
        view.BackgroundTransparency = 1
        view.TextXAlignment = Enum.TextXAlignment.Left
    else
        local radius = Instance.new("UICorner")
        radius.CornerRadius = UDim.new(0, 6)
        radius.Parent = view
    end
    view.Parent = surface
    return view
end
local headline = item("TextLabel", "Multiplayer playtests")
headline.TextSize, headline.Font = 19, Enum.Font.GothamBold
item(
    "TextLabel",
    "Use an unpublished local copy. Do not save or publish during a test. Studio runs the place's scripts, including any game adapters. Use offline test data."
)
local allow = item("TextButton", "Enable local bridge", 34)
local status = item("TextLabel", "Bridge off. Stage a demo or paste a plan below.")
status.TextColor3 = Color3.fromRGB(142, 222, 212)
local plan = item("TextLabel", "No test staged.")
local summary = item("TextLabel", "")
summary.Visible = false
local accept = item("TextButton", "Approve and start in Studio", 38)
accept.BackgroundColor3 = Color3.fromRGB(36, 116, 107)
local decline = item("TextButton", "Discard staged request", 32)
accept.Visible, decline.Visible = false, false
local demo = item("TextButton", "Stage four-player Signal Relay", 36)
local reproduce = item("TextButton", "Stage duplicate-reward bug", 34)
local repair = item("TextButton", "Review fixed rewards rerun", 34)
repair.Visible = false
local actions = item("TextLabel", "Local handoff")
actions.Font = Enum.Font.GothamBold
local json = item("TextBox", "", 100)
json.MultiLine, json.ClearTextOnFocus = true, false
-- The compact report can contain tens of thousands of characters. Avoid
-- reflowing it on every dock resize. Ctrl+A still selects the entire report.
json.TextWrapped, json.ClipsDescendants = false, true
json.TextSize = 12
json.TextXAlignment, json.TextYAlignment = Enum.TextXAlignment.Left, Enum.TextYAlignment.Top
json.PlaceholderText = "Paste a request, or copy the completed report here."
local loadPlan = item("TextButton", "Stage pasted request", 32)
item(
    "TextLabel",
    "Select the field, then use Select All and Copy for the full report. Use Studio Stop to interrupt a test."
)

local function available()
    local ok, idle = pcall(function()
        return StudioTest.EditModeActive
    end)
    if not studioOK or not ok then
        return false, "Update Studio to a version supporting multiplayer test automation."
    end
    if not idle or Run:IsRunning() then
        return false, "Stop other Studio tests first."
    end
    if game.GameId ~= 0 or game.PlaceId ~= 0 then
        return false, "Use a new unpublished local place. Published place IDs are blocked."
    end
    if #owned > 0 then
        return false, "Review the temporary test scripts or discard the local copy."
    end
    return true
end

local function record(label, action)
    local token = History:TryBeginRecording("AgentHarnessPlaytests", label)
    assert(token, "Could not start an edit recording")
    local success = pcall(action)
    History:FinishRecording(
        token,
        success and Enum.FinishRecordingOperation.Commit or Enum.FinishRecordingOperation.Cancel
    )
    assert(success, "Recording cancelled")
end
local function removeScripts()
    if #owned == 0 then
        return true
    end
    return pcall(function()
        record("Remove temporary playtest scripts", function()
            for _, entry in ipairs(owned) do
                local object = entry.object
                if object.Parent then
                    assert(
                        object.Parent == entry.parent
                            and object.Name == entry.name
                            and object:GetAttribute("Session") == entry.session
                            and object.Source == entry.source
                            and #object:GetChildren() == 0,
                        "A temporary script changed"
                    )
                end
            end
            for _, entry in ipairs(owned) do
                if entry.object.Parent then
                    entry.object:Destroy()
                end
            end
        end)
        table.clear(owned)
    end)
end
local function insertScripts(session)
    local starter = game:GetService("StarterPlayer"):FindFirstChildOfClass("StarterPlayerScripts")
    assert(starter, "No StarterPlayerScripts")
    local function add(parent, name, class, source)
        assert(not parent:FindFirstChild(name), "Temporary script names already exist")
        local object = Instance.new(class)
        object.Name = name
        object:SetAttribute("Session", session)
        -- Only initialise new, unparented instances. Never replace existing source.
        object.Source = source
        table.insert(owned, { object = object, parent = parent, name = name, source = source, session = session })
        object.Parent = parent
    end
    record("Insert temporary playtest scripts", function()
        add(game:GetService("ServerScriptService"), "AgentHarnessRunner", "Script", serverSource)
        add(starter, "AgentHarnessParticipant", "LocalScript", clientSource)
    end)
end

local function show(report)
    current = report
    status.Text = report.detail
    local staged = report.state == "staged"
    summary.Visible = report.state == "complete"
    accept.Visible, decline.Visible = staged, staged
    demo.Visible, reproduce.Visible, loadPlan.Visible =
        not staged and not running, not staged and not running, not staged and not running
    repair.Visible = demo.Visible and lastDemo ~= nil
    if staged then
        local r = queue.active
        dock.Enabled = true
        plan.Text = string.format(
            "%s • %d players • %d s • seed %d\n%s\n%s\n%s",
            r.mode == "demo" and (r.demoFault and "Signal Relay • duplicate payouts" or "Signal Relay • one payout")
                or "Game adapters",
            r.players,
            r.durationSeconds,
            r.seed,
            r.id,
            table.concat(r.checks, ", "),
            r.mode == "demo"
                    and "The demo tries W and F for movement and combat. If unavailable, it can issue local walk and strike actions separately."
                or "Review AgentHarnessScenario and AgentHarnessScenarioClient first. They can run game code and request in-game keys."
        ) .. "\nAdds two temporary scripts to this local copy and removes them when the test ends."
        if r.baselineId then
            plan.Text ..= "\nCompare against " .. r.baselineId
        end
        surface.CanvasPosition = Vector2.zero
    elseif not running then
        plan.Text = report.id .. " • " .. report.state
    end
    if report.state == "complete" then
        local lines = {}
        local counts = { pass = 0, fail = 0, unavailable = 0 }
        for _, a in ipairs(report.assertions) do
            if type(a) == "table" and counts[a.result] then
                counts[a.result] += 1
            end
            if type(a) == "table" and a.result ~= "pass" and #lines < 10 then
                table.insert(
                    lines,
                    Protocol.text(
                        tostring(a.actor)
                            .. " • "
                            .. tostring(a.check)
                            .. " • "
                            .. tostring(a.result)
                            .. " • "
                            .. tostring(a.observed)
                    )
                )
            end
        end
        summary.Text = string.format(
            "%d observations • %d measurements • %.1f s\n%d passed • %d failed • %d unavailable",
            #report.assertions,
            #report.samples,
            (tonumber(report.elapsedMs) or 0) / 1000,
            counts.pass,
            counts.fail,
            counts.unavailable
        )
        if #lines > 0 then
            summary.Text ..= "\n" .. table.concat(lines, "\n")
        end
        json.Text = Http:JSONEncode(report)
        surface.CanvasPosition = Vector2.zero
    end
end

local function stage(request)
    local ok, why = available()
    if not ok then
        local id = type(request) == "table" and Protocol.validId(request.id) and request.id or "invalid"
        return Protocol.message(id, "error", why)
    end
    local response = queue.stage(request)
    if response.state == "staged" then
        show(response)
    end
    return response
end
local function invoke(op, value)
    if type(value) ~= "string" or #value > 2048 then
        return Protocol.message("invalid", "error", "Invalid request size.")
    end
    if op == "stage" then
        local valid, data = pcall(function()
            return Http:JSONDecode(value)
        end)
        if valid then
            return stage(data)
        end
    elseif op == "status" or op == "report" then
        return queue.read(value, op == "report")
    end
    return Protocol.message("invalid", "error", "Expected a request, status or report.")
end
local function closeBridge()
    if not bridge then
        return
    end
    bridge.OnInvoke = nil
    bridge:Destroy()
    bridge = nil
end
allow.Activated:Connect(function()
    if running then
        return
    end
    if bridge then
        closeBridge()
        allow.Text, status.Text = "Enable local bridge", "Bridge off. Local controls still work."
        return
    end
    local ok, why = available()
    if not ok then
        status.Text = why
        return
    end
    if ServerStorage:FindFirstChild(bridgeName) then
        status.Text = "Bridge name already taken. No change made."
        return
    end
    local endpoint = Instance.new("BindableFunction")
    endpoint.Name, endpoint.Archivable = bridgeName, false
    endpoint.OnInvoke = function(op, value)
        -- Untrusted callers cannot start, edit, interrupt, approve, or load code.
        local success, answer = pcall(invoke, op, value)
        return Http:JSONEncode(success and answer or Protocol.message("invalid", "error", "Rejected request."))
    end
    endpoint.Parent = ServerStorage
    bridge = endpoint
    allow.Text, status.Text = "Disable local bridge", "Bridge on. Review any requests before starting."
end)
local function localDemo(fault, baseline)
    local rerun = {}
    if baseline then
        for _, name in ipairs({ "leave", "reconnect", "rewards", "profile" }) do
            if table.find(baseline.checks, name) then
                table.insert(rerun, name)
            end
        end
    end
    local request = {
        schema = Protocol.schema,
        id = Http:GenerateGUID(false),
        mode = "demo",
        players = baseline and baseline.players or 4,
        seed = baseline and baseline.seed or 37,
        durationSeconds = baseline and baseline.durationSeconds or 120,
        demoFault = fault,
        baselineId = baseline and baseline.id,
        checks = baseline and rerun or {
            "lobby",
            "matchmaking",
            "movement",
            "combat",
            "inventory",
            "progression",
            "leave",
            "rewards",
            "profile",
        },
    }
    local reply = stage(request)
    if reply.state == "error" then
        status.Text = reply.detail
    end
end
demo.Activated:Connect(function()
    localDemo(false, nil)
end)
reproduce.Activated:Connect(function()
    localDemo(true, nil)
end)
repair.Activated:Connect(function()
    if lastDemo then
        localDemo(false, lastDemo)
    end
end)
loadPlan.Activated:Connect(function()
    local result = invoke("stage", json.Text)
    if result.state == "error" then
        status.Text = result.detail
    end
end)
decline.Activated:Connect(function()
    if running or not queue.active then
        return
    end
    local id = queue.active.id
    queue.finish(id, Protocol.message(id, "cancelled", "Request discarded. No test was started."))
    show(queue.read(id))
end)

local function run(request)
    local session = Http:GenerateGUID(false)
    insertScripts(session)
    local result = StudioTest:ExecuteMultiplayerTestAsync(request.players, { session = session, request = request })
    if result == nil then
        return Protocol.message(request.id, "cancelled", "Studio stopped the session without a report.")
    end
    assert(type(result) == "string" and #result <= Protocol.maxBytes)
    local row = Http:JSONDecode(result)
    assert(
        type(row) == "table" and row.id == request.id and row.schema == Protocol.schema and type(row.detail) == "string"
    )
    assert(row.state == "complete" or row.state == "error")
    if row.state == "complete" then
        assert(type(row.assertions) == "table" and type(row.samples) == "table" and type(row.limitations) == "table")
        row.request = request
        assert(#Http:JSONEncode(row) <= Protocol.maxBytes)
    end
    return row
end
accept.Activated:Connect(function()
    if running or not queue.active then
        return
    end
    local ok, why = available()
    if not ok then
        status.Text = why
        return
    end
    local request = queue.active
    running = true
    queue.start(request.id)
    show(queue.read(request.id))
    task.spawn(function()
        local success, result = pcall(run, request)
        if unloaded then
            return
        end
        if not success then
            result = Protocol.message(
                request.id,
                "error",
                "Studio could not run this test. Check script injection permission, starter scripts and Studio Output."
            )
        end
        local untilTime = os.clock() + 6
        repeat
            task.wait(0.1)
        until StudioTest.EditModeActive or os.clock() >= untilTime
        if not removeScripts() then
            result = Protocol.message(
                request.id,
                "error",
                "Temporary scripts could not be safely removed. Discard the test copy without saving."
            )
        end
        lastDemo = nil
        if request.mode == "demo" and request.demoFault and result.state == "complete" then
            for _, assertion in ipairs(result.assertions) do
                if type(assertion) == "table" and assertion.check == "rewards" and assertion.result == "fail" then
                    lastDemo = request
                    break
                end
            end
        end
        queue.finish(request.id, result)
        running = false
        show(result)
    end)
end)
plugin.Unloading:Connect(function()
    unloaded = true
    closeBridge()
    removeScripts()
end)
