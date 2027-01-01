-- The host prepends the decoded request. No place source, console output or
-- model response is compiled or evaluated by any of these operations.
local function requireThat(condition, code)
    if not condition then error("AH/" .. code, 0) end
    return condition
end

local roots = {
    Workspace = true, ReplicatedFirst = true, ReplicatedStorage = true, ServerStorage = true,
    ServerScriptService = true, StarterGui = true, StarterPlayer = true, StarterPack = true,
    Lighting = true, SoundService = true, Teams = true, Players = true, MaterialService = true,
}
local function allowed(node)
    return node.Parent ~= game or roots[node.ClassName] == true
end
local function child(parent, name)
    local chosen
    for _, object in ipairs(parent:GetChildren()) do
        if object.Name == name and allowed(object) then
            requireThat(not chosen, "ambiguous")
            chosen = object
        end
    end
    return chosen
end
local function find(path)
    local node = game
    for _, name in ipairs(path) do
        node = requireThat(child(node, name), "missing")
    end
    return node
end
local function location(node)
    local path = {}
    while node and node ~= game do
        requireThat(#path < 32 and #node.Name > 0 and #node.Name <= 160 and allowed(node), "bounds")
        table.insert(path, 1, node.Name)
        node = node.Parent
    end
    requireThat(node == game, "missing")
    return path
end
local function instance(node)
    return {path = location(node), class = node.ClassName, children = #node:GetChildren()}
end
local function scriptType(node)
    return node:IsA("Script") or node:IsA("LocalScript") or node:IsA("ModuleScript")
end
local function finite(n)
    return type(n) == "number" and n == n and math.abs(n) <= 1000000
end
local function editOnly()
    requireThat(not game:GetService("RunService"):IsRunning(), "edit")
end
local function record(label, apply)
    editOnly()
    local history = game:GetService("ChangeHistoryService")
    -- Studio's MCP executor can already own this plugin's recording. Only
    -- finish a recording we started here, never the calling tool's transaction.
    if history:IsRecordingInProgress() then return apply() end
    local id = requireThat(history:TryBeginRecording("AgentHarness", label), "history")
    local ok, result = pcall(apply)
    local complete = Enum.FinishRecordingOperation
    history:FinishRecording(id, if ok then complete.Commit else complete.Cancel)
    if not ok then error(result, 0) end
    return result
end
