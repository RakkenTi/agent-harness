-- In-process protocol fixture. Uses Roblox datatypes, simulated API calls and
-- deterministic synchronous callbacks. It does not start Studio or send input.
local luau = require("@lune/luau")
local fs = require("@lune/fs")
local R = require("@lune/roblox")
local serde = require("@lune/serde")
local pluginText = fs.readFile("roblox-studio/AgentHarnessPlaytests.lua")
local function signal()
    local callbacks = {}
    return {
        Connect = function(_, fn)
            callbacks[fn] = true
            return {
                Disconnect = function()
                    callbacks[fn] = nil
                end,
            }
        end,
        fire = function(_, ...)
            for callback in pairs(callbacks) do
                callback(...)
            end
        end,
    }
end
local function run(source, name, globals)
    for _, key in ipairs({ "Vector2", "Vector3", "Color3", "CFrame", "UDim", "UDim2", "Enum" }) do
        globals[key] = R[key]
    end
    luau.load(source, { debugName = name, environment = globals, injectGlobals = true })()
end
local function services(list)
    function list:GetService(name)
        return assert(self[name], "Missing mocked service " .. name)
    end
    return list
end
local function new(options)
    local opts = options or {}
    local state = { launches = 0, keys = 0, players = 0, bindings = 0, acknowledgements = 0, pressed = 0 }
    local instances = {}
    local function create(class)
        local object = { ClassName = class, Name = class, Activated = signal(), _attrs = {} }
        table.insert(instances, object)
        function object:FindFirstChild(name)
            for _, other in ipairs(instances) do
                if other.Parent == self and other.Name == name then
                    return other
                end
            end
            return nil
        end
        object.FindFirstChildOfClass = object.FindFirstChild
        function object:Destroy()
            self.Parent = nil
        end
        function object:GetChildren()
            local children = {}
            for _, other in ipairs(instances) do
                if other.Parent == self then
                    table.insert(children, other)
                end
            end
            return children
        end
        function object:IsA(name)
            return self.ClassName == name
        end
        function object:SetAttribute(key, v)
            self._attrs[key] = v
        end
        function object:GetAttribute(key)
            return self._attrs[key]
        end
        return object
    end
    local guid = 0
    local http = {
        GenerateGUID = function()
            guid += 1
            return "nonce_" .. guid
        end,
        JSONEncode = function(_, value)
            return serde.encode("json", value)
        end,
        JSONDecode = function(_, text)
            return serde.decode("json", text)
        end,
    }
    local host = { EditModeActive = true }
    local editor = services({
        PlaceId = opts.published and 1 or 0,
        GameId = 0,
        RunService = {
            IsStudio = function()
                return true
            end,
            IsRunning = function()
                return false
            end,
        },
        ChangeHistoryService = {
            TryBeginRecording = function()
                return not opts.denyEdit
            end,
            FinishRecording = function() end,
        },
        HttpService = http,
        StudioTestService = host,
        ServerStorage = create("ServerStorage"),
        ServerScriptService = create("ServerScriptService"),
        StarterPlayer = create("StarterPlayer"),
    })
    local starter = create("StarterPlayerScripts")
    starter.Parent = editor.StarterPlayer
    if opts.occupied then
        local existing = create("LocalScript")
        existing.Name, existing.Source, existing.Parent = "AgentHarnessParticipant", "owned by game", starter
    end
    function state.scripts()
        return editor.ServerScriptService:FindFirstChild("AgentHarnessRunner"),
            starter:FindFirstChild("AgentHarnessParticipant")
    end
    local function simulate(count, args)
        local server, client = state.scripts()
        assert(
            server
                and client
                and server:GetAttribute("Session") == args.session
                and client:GetAttribute("Session") == args.session
        )
        if opts.changed then
            server.Source = "changed during test"
        end
        if opts.stop then
            return nil
        end
        local session = {
            GetTestArgs = function()
                return args
            end,
        }
        local actors, channels = {}, {}
        local players = {
            PlayerRemoving = signal(),
            GetPlayers = function()
                return table.clone(actors)
            end,
        }
        local replicated = create("ReplicatedStorage")
        local bus
        local heartbeat = signal()
        local function runService(isServer)
            return {
                IsStudio = function()
                    return true
                end,
                IsClient = function()
                    return not isServer
                end,
                IsServer = function()
                    return isServer
                end,
                Heartbeat = heartbeat,
                BindToRenderStep = function(_, _, _, _)
                    state.bindings += 1
                end,
                UnbindFromRenderStep = function()
                    state.bindings -= 1
                end,
            }
        end
        local stats = {
            InstanceCount = 2500,
            MemoryTrackingEnabled = not opts.noMemoryTracking,
            GetMemoryUsageMbForTag = function(_, tag)
                assert(tag == R.Enum.DeveloperMemoryTag.LuaHeap)
                return 16.3
            end,
            PhysicsReceiveKbps = 3,
            PhysicsSendKbps = 2,
            MovingPrimitivesCount = 40,
            DataReceiveKbps = 20,
            DataSendKbps = 12,
            PhysicsStepTime = 0.002,
            HeartbeatTime = 0.004,
            SceneDrawcallCount = 240,
            SceneTriangleCount = 125000,
            GetTotalMemoryUsageMb = function()
                return 185.5
            end,
        }
        if not opts.noFrame then
            stats.FrameTime = 0.016
        end
        local elapsed = 0
        local clock = {
            clock = function()
                return elapsed
            end,
        }
        local workspace = { GetServerTimeNow = clock.clock }
        local task = {}
        local queued = {}
        local function later(after, callback)
            table.insert(queued, { at = elapsed + after, callback = callback })
        end
        local watchdog, deadline
        local function tick(amount)
            elapsed += amount
            heartbeat:fire(amount)
            if watchdog and elapsed >= deadline then
                local fn = watchdog
                watchdog = nil
                fn()
            end
            for index = #queued, 1, -1 do
                if queued[index].at <= elapsed then
                    table.remove(queued, index).callback()
                end
            end
        end
        function task.delay(seconds, fn)
            deadline, watchdog = seconds, fn
        end
        local output
        function session:EndTest(value)
            assert(not output, "duplicate EndTest")
            output = value
        end
        local function module(name)
            if not opts.adapter then
                return nil
            end
            local script = create("ModuleScript")
            script.Name = name
            return script
        end
        local function loadModule(target)
            return {
                run = function(phase, context)
                    return opts.adapter(target.Name, phase, context, tick)
                end,
            }
        end
        local function join(index)
            local p = create("Player")
            p.UserId = index
            if opts.wrongSeat and index > count then
                function p:GetAttribute(key)
                    if key == "RelaySeatXP" or key == "RelayCoins" then
                        return 999
                    end
                    return self._attrs[key]
                end
            end
            p.Parent = players
            table.insert(actors, p)
            state.players += 1
            local root = create("HumanoidRootPart")
            p.Character = create("Model")
            root.Parent = p.Character
            local humanoid = create("Humanoid")
            humanoid.Parent = p.Character
            function humanoid:Move(direction, relativeToCamera)
                assert(not relativeToCamera)
                if not opts.immobile then
                    root.Position += direction * 8
                end
            end
            function p.Character:PivotTo(cf)
                root.Position = cf.Position
            end
            function p:WaitForChild(name)
                assert(name == "PlayerGui")
                return {}
            end
            local input = {
                InputBegan = signal(),
                InputEnded = signal(),
                IsKeyDown = function()
                    return opts.held == true
                end,
                GetFocusedTextBox = function()
                    return opts.focused and {} or nil
                end,
            }
            function input:CreateVirtualInput()
                if opts.noInput then
                    return nil
                end
                return {
                    SendKey = function(_, down, key, repeatKey)
                        assert(not repeatKey)
                        if not down then
                            state.keys -= 1
                            if not opts.noEnded then
                                self.InputEnded:fire({ KeyCode = key }, false)
                            end
                            return
                        end
                        state.keys += 1
                        state.pressed += 1
                        if opts.delayedInput and index == 1 and key == R.Enum.KeyCode.W then
                            tick(8.25)
                        end
                        if not opts.noBegan then
                            self.InputBegan:fire({ KeyCode = key }, false)
                        end
                        if key == R.Enum.KeyCode.W and root.Position and not opts.immobile then
                            root.Position -= R.Vector3.new(0, 0, 8)
                        end
                    end,
                }
            end
            local clientSession = {
                CanLeaveTest = function()
                    return not opts.cannotLeave
                end,
            }
            function clientSession:LeaveTest()
                assert(not opts.cannotLeave)
                players.PlayerRemoving:fire(p)
                p.Parent = nil
                table.remove(actors, assert(table.find(actors, p)))
            end
            local proxy = {
                OnClientEvent = signal(),
                IsA = function(_, name)
                    return name == "RemoteEvent"
                end,
            }
            function proxy:GetAttribute(name)
                return bus:GetAttribute(name)
            end
            function proxy:FireServer(...)
                if opts.ignorePlayer ~= index then
                    local id, result = ...
                    if result == "received" then
                        state.acknowledgements += 1
                    elseif id == 1 and opts.lostReply == index then
                        return
                    elseif id == 1 and opts.replyLatency then
                        local packet = table.pack(...)
                        later(opts.replyLatency, function()
                            bus.OnServerEvent:fire(p, table.unpack(packet, 1, packet.n))
                        end)
                        return
                    end
                    bus.OnServerEvent:fire(p, ...)
                end
            end
            channels[p] = proxy
            local storage = {
                WaitForChild = function(_, name)
                    assert(name == bus.Name)
                    return proxy
                end,
                FindFirstChild = function(_, name)
                    return module(name)
                end,
            }
            local servicesForClient = services({
                IsLoaded = function()
                    return true
                end,
                Players = { LocalPlayer = p },
                Stats = stats,
                UserInputService = input,
                RunService = runService(false),
                StudioTestService = clientSession,
                ReplicatedStorage = storage,
            })
            run(client.Source, "participant", {
                game = servicesForClient,
                workspace = workspace,
                script = client,
                task = { wait = tick },
                os = clock,
                Instance = { new = create },
                require = loadModule,
            })
        end
        function session:AddPlayers(n)
            assert(n == 1)
            join(opts.sameAccount and count or count + 1)
        end
        function task.wait(seconds)
            if not bus then
                error("No server bus")
            end
            if #actors == 0 then
                for index = 1, count do
                    join(index)
                end
            end
            tick(seconds)
        end
        local function serverCreate(class)
            local object = create(class)
            if class == "RemoteEvent" then
                bus = object
                bus.OnServerEvent = signal()
                function bus:FireClient(p, ...)
                    if opts.lostCue == p.UserId and select(1, ...) == 1 then
                        return
                    end
                    if opts.expired == p.UserId and select(1, ...) == 1 then
                        local packet = table.pack(...)
                        packet[5] = elapsed - 1
                        channels[p].OnClientEvent:fire(table.unpack(packet, 1, packet.n))
                        return
                    end
                    channels[p].OnClientEvent:fire(...)
                    if opts.duplicate then
                        channels[p].OnClientEvent:fire(...)
                    end
                end
            end
            return object
        end
        local servicesForServer = services({
            Players = players,
            Stats = stats,
            StudioTestService = session,
            ReplicatedStorage = replicated,
            HttpService = http,
            RunService = runService(true),
            ServerStorage = {
                FindFirstChild = function(_, name)
                    return module(name)
                end,
            },
        })
        run(server.Source, "runner", {
            game = servicesForServer,
            workspace = workspace,
            script = server,
            task = task,
            os = clock,
            Instance = { new = serverCreate },
            require = loadModule,
        })
        assert(output, "Server failed to end test")
        assert(#output < 48 * 1024)
        state.bytes = #output
        return output
    end
    function host:ExecuteMultiplayerTestAsync(count, args)
        state.launches += 1
        self.EditModeActive = false
        local ok, response = pcall(simulate, count, args)
        self.EditModeActive = true
        if not ok then
            state.error = response
            error(response)
        end
        return response
    end
    local plugin = {
        Unloading = signal(),
        CreateToolbar = function()
            return {
                CreateButton = function()
                    return { Click = signal() }
                end,
            }
        end,
        CreateDockWidgetPluginGuiAsync = function(_, id)
            assert(id == "AgentHarnessPlaytestsPanel2")
            return { GetPropertyChangedSignal = signal }
        end,
    }
    run(pluginText, "plugin", {
        game = editor,
        plugin = plugin,
        DockWidgetPluginGuiInfo = {
            new = function(dock, _, _, width, height, minWidth, minHeight)
                assert(dock == R.Enum.InitialDockState.Float)
                assert(width == 480 and height == 720 and minWidth == 360 and minHeight == 420)
                return {}
            end,
        },
        Instance = { new = create },
        task = {
            spawn = function(fn)
                fn()
            end,
            wait = function() end,
        },
    })
    function state.click(text)
        for _, o in ipairs(instances) do
            if o.ClassName == "TextButton" and o.Visible ~= false and o.Text == text then
                o.Activated:fire()
                if state.error then
                    error(state.error)
                end
                return
            end
        end
        error("No visible button: " .. text)
    end
    function state.bridge()
        return editor.ServerStorage:FindFirstChild("AgentHarnessPlaytestsV1")
    end
    function state.invoke(op, input)
        local bridge = assert(state.bridge())
        assert(not bridge.Archivable)
        local value = type(input) == "table" and http:JSONEncode(input) or input
        return http:JSONDecode(bridge.OnInvoke(op, value))
    end
    function state.close()
        plugin.Unloading:fire()
    end
    return state
end
return new
