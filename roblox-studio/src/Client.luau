local Run = game:GetService("RunService")
if not Run:IsStudio() or not Run:IsClient() then
    return
end

-- GetTestArgs is unreliable in LocalScripts. Only the in-test server creates
-- this per-run RemoteEvent. A stale client script exits without sending input.
local session = script:GetAttribute("Session")
if type(session) ~= "string" then
    return
end
local storage = game:GetService("ReplicatedStorage")
local remote = storage:WaitForChild("AgentHarnessBus_" .. session, 30)
if not remote or not remote:IsA("RemoteEvent") then
    return
end
local StudioTest = game:GetService("StudioTestService")
local Input = game:GetService("UserInputService")
local Players = game:GetService("Players")
local player = Players.LocalPlayer
local stats = game:GetService("Stats")
local profile = Metrics.new(remote:GetAttribute("Profile") == true, true)
local demo = remote:GetAttribute("Demo") == true
local lastSample = -1
if remote:GetAttribute("Profile") then
    Run.Heartbeat:Connect(function()
        if os.clock() - lastSample >= 0.25 then
            lastSample = os.clock()
            profile:sample(stats)
        end
    end)
end

local hud
if demo then
    local gui = Instance.new("ScreenGui")
    gui.Name = "SignalRelay"
    gui.ResetOnSpawn = false
    hud = Instance.new("TextLabel")
    hud.AnchorPoint = Vector2.new(0.5, 0)
    hud.Position = UDim2.fromScale(0.5, 0.03)
    hud.Size = UDim2.new(0.8, 0, 0, 54)
    hud.BackgroundColor3 = Color3.fromRGB(18, 29, 48)
    hud.TextColor3 = Color3.fromRGB(206, 250, 227)
    hud.Font = Enum.Font.GothamMedium
    hud.TextSize = 15
    hud.TextWrapped = true
    hud.Text = "SIGNAL RELAY   /   Joining lobby"
    hud.Parent = gui
    gui.Parent = player:WaitForChild("PlayerGui", 5)
end

-- Only Studio's documented virtual input can send keys. Never target the OS,
-- Studio windows, CoreGui, a focused text field or a manually entered key code.
local keys = {
    W = Enum.KeyCode.W,
    A = Enum.KeyCode.A,
    S = Enum.KeyCode.S,
    D = Enum.KeyCode.D,
    Space = Enum.KeyCode.Space,
    E = Enum.KeyCode.E,
    F = Enum.KeyCode.F,
}
local function virtualKey(name, duration)
    local key = keys[name]
    duration = duration or 0.12
    if not key or type(duration) ~= "number" or not (duration >= 0.05 and duration <= 1.5) then
        return false, "Unsupported key or hold length"
    end
    if Input:GetFocusedTextBox() ~= nil or Input:IsKeyDown(key) then
        return false, "A text box has focus or this key is already held"
    end
    local made, input = pcall(function()
        return Input:CreateVirtualInput()
    end)
    if not made or not input then
        return false, "Studio virtual input is unavailable", true
    end
    local observed, consumed, ended = false, false, false
    local connection = Input.InputBegan:Connect(function(event, processed)
        if event.KeyCode == key then
            observed, consumed = not processed, processed
        end
    end)
    local ending = Input.InputEnded:Connect(function(event)
        if event.KeyCode == key then
            ended = true
        end
    end)
    local down = pcall(function()
        input:SendKey(true, key, false)
    end)
    local released = false
    if down then
        task.wait(duration)
        released = pcall(function()
            input:SendKey(false, key, false)
        end)
        -- Studio can deliver input events on the following frame.
        local deadline = os.clock() + 0.65
        while released and not ended and os.clock() < deadline do
            task.wait(0.03)
        end
    end
    connection:Disconnect()
    ending:Disconnect()
    if not down then
        return false, "Studio declined the key press", true
    elseif not released then
        return false, "Studio declined the key release"
    elseif consumed then
        return false, "InputBegan was consumed by the UI"
    elseif not observed then
        return false, "No InputBegan event in this client", true
    elseif not ended then
        return false, "No InputEnded event in this client"
    end
    return true, "InputBegan and InputEnded observed"
end

-- The custom game adapter receives only the documented boolean result.
local function press(name, duration)
    local ok = virtualKey(name, duration)
    return ok
end

-- Only the disposable demo can try controller-level movement separately.
-- Reapply after default controls and always unbind on completion.
local function walk()
    local character = player.Character
    local humanoid = character and character:FindFirstChildOfClass("Humanoid")
    if not humanoid then
        return false
    end
    local binding = "SignalRelay_" .. session
    local forward = Vector3.new(0, 0, -1)
    local function move()
        if humanoid.Parent == character then
            humanoid:Move(forward, false)
        end
    end
    Run:BindToRenderStep(binding, Enum.RenderPriority.Character.Value + 1, move)
    local success = pcall(function()
        move()
        task.wait(0.6)
    end)
    Run:UnbindFromRenderStep(binding)
    if humanoid.Parent == character then
        humanoid:Move(Vector3.zero, false)
    end
    return success
end

local function waitForDeck(start, expires)
    if not start then
        return true
    end
    local deadline = math.min(expires - 2, workspace:GetServerTimeNow() + 8)
    repeat
        local root = player.Character and player.Character:FindFirstChild("HumanoidRootPart")
        if root and (root.Position - start).Magnitude <= 6 then
            return true
        end
        task.wait(0.08)
    until workspace:GetServerTimeNow() >= deadline
    return false
end

local spectator = false
local function demoStep(phase, slot, start, expires)
    if hud then
        hud.Text = "SIGNAL RELAY   /   P" .. slot .. "   /   " .. string.upper(phase)
    end
    if phase == "movement" or phase == "combat" then
        local movement = phase == "movement"
        local key = movement and "W" or "F"
        local expected = "Observe " .. key .. " in the game"
        if not waitForDeck(start, expires) then
            return "fail", "Replicate the relay deck spawn", "Client avatar did not reach its lane"
        end
        if workspace:GetServerTimeNow() + 2 >= expires then
            return "fail", expected, "Insufficient time left to safely release a key"
        end
        local pressed, reason, alternate = virtualKey(key, movement and 0.6 or 0.15)
        if pressed then
            return "pass", expected, reason
        end
        if alternate and Input:GetFocusedTextBox() == nil and workspace:GetServerTimeNow() + 1 < expires then
            if not movement then
                return "unavailable", expected, reason .. ". Sent demo strike separately.", "strike"
            elseif walk() then
                return "unavailable", expected, reason .. ". Tried Humanoid movement separately.", "walk"
            end
        end
        return "unavailable", expected, reason
    end
    -- Read replicated values on the simulated player, independently of the ledger.
    if phase == "reconnect" then
        spectator = true
        local deadline = os.clock() + 5
        while
            (player:GetAttribute("RelaySpectator") == nil or player:GetAttribute("RelaySeatXP") == nil)
            and os.clock() < deadline
        do
            task.wait(0.05)
        end
        local actual = player:GetAttribute("RelaySeatXP")
        local watching = player:GetAttribute("RelaySpectator") == true
        local expected = remote:GetAttribute("Progression") and 25 or 0
        return (watching and actual == expected) and "pass" or "fail",
            "Spectator sees " .. expected .. " seat XP",
            (watching and "Spectator" or "Active player") .. " sees " .. tostring(actual) .. " XP"
    end
    if phase == "inventory" or phase == "progression" or phase == "rewards" then
        local attr = ({ inventory = "RelayCells", progression = "RelayXP", rewards = "RelayCoins" })[phase]
        local expected = ({ inventory = 1, progression = 25, rewards = spectator and 0 or 10 })[phase]
        local deadline = os.clock() + 5
        while player:GetAttribute(attr) == nil and os.clock() < deadline do
            task.wait(0.05)
        end
        local actual = player:GetAttribute(attr)
        if hud then
            hud.Text ..= "   ·   " .. tostring(actual)
        end
        return actual == expected and "pass" or "fail", "Replicated " .. attr .. " = " .. expected, tostring(actual)
    end
    return "pass", "Receive scenario cue", "Received " .. phase
end

local function adapterStep(phase, slot, seed)
    local module = storage:FindFirstChild("AgentHarnessScenarioClient")
    if not module or not module:IsA("ModuleScript") then
        return "unavailable", "Client instrumentation", "Missing AgentHarnessScenarioClient"
    end
    local adapter = require(module)
    local passed, expected, observed = adapter.run(phase, { player = player, slot = slot, seed = seed, key = press })
    if type(passed) ~= "boolean" or type(expected) ~= "string" or type(observed) ~= "string" then
        return "unavailable", "Client instrumentation", "Adapter did not provide a boolean and two descriptions"
    end
    return passed and "pass" or "fail", expected, observed
end

local lastCue, busy = 0, false
remote.OnClientEvent:Connect(function(serial, phase, slot, seed, expires, start)
    if type(serial) ~= "number" or serial <= lastCue then
        return
    end
    lastCue = serial
    remote:FireServer(serial, "received")
    if type(expires) ~= "number" or workspace:GetServerTimeNow() >= expires then
        remote:FireServer(serial, "fail", "Current cue", "Cue expired before delivery")
        return
    end
    if phase == "profile" then
        profile:sample(stats)
        remote:FireServer(serial, profile:export())
    elseif busy then
        remote:FireServer(serial, "fail", "Previous step finished", "A previous client step is still running")
    elseif phase == "leave" then
        local supported, allowed = pcall(function()
            return StudioTest:CanLeaveTest()
        end)
        if not supported or not allowed then
            remote:FireServer(serial, "unavailable", "Leave Studio test", "Client cannot leave this test")
            return
        end
        remote:FireServer(serial, "pass", "Leave Studio test", "Client requested disconnect")
        task.wait(0.15)
        StudioTest:LeaveTest()
    else
        busy = true
        local ok, result, expected, observed, action = pcall(function()
            return profile:measure(phase, function()
                if demo then
                    return demoStep(phase, slot, start, expires)
                end
                return adapterStep(phase, slot, seed)
            end)
        end)
        busy = false
        if not ok or #expected > 384 or #observed > 384 then
            remote:FireServer(
                serial,
                "fail",
                "Client step returns normally",
                "Client adapter failed or returned too much text"
            )
        else
            remote:FireServer(serial, result, expected, observed, action)
        end
    end
end)
-- On a cold multi-client launch StarterPlayerScripts can run before the avatar
-- or controls have loaded. Wait for a few responsive ticks before the server
-- positions the initial roster. A slow client still gets a bounded trial.
if remote:GetAttribute("Warmup") then
    local deadline = os.clock() + 24
    local stable = 0
    while stable < 3 and os.clock() < deadline do
        local before = os.clock()
        task.wait(0.12)
        local character = player.Character
        if
            game:IsLoaded()
            and character
            and character:FindFirstChild("HumanoidRootPart")
            and os.clock() - before <= 0.5
        then
            stable += 1
        else
            stable = 0
        end
    end
end
remote:FireServer(0, "ready")
