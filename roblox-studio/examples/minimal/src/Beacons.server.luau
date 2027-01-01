local Players = game:GetService("Players")
local trail = require(game:GetService("ReplicatedStorage"):WaitForChild("Trail"))

for index, step in ipairs(trail) do
    local pad = Instance.new("Part")
    pad.Name = step.name
    pad.Anchored = true
    pad.Size = Vector3.new(7, 0.5, 7)
    pad.Position = Vector3.new(step.x, 0.25, step.z)
    pad.Color = step.color
    pad.Material = Enum.Material.Neon

    local sign = Instance.new("BillboardGui")
    sign.Size = UDim2.fromOffset(160, 40)
    sign.StudsOffset = Vector3.new(0, 3, 0)
    sign.Parent = pad
    local label = Instance.new("TextLabel")
    label.Size = UDim2.fromScale(1, 1)
    label.BackgroundTransparency = 1
    label.TextColor3 = step.color
    label.TextStrokeTransparency = 0.25
    label.Font = Enum.Font.GothamBold
    label.TextSize = 22
    label.Text = string.format("%d  %s", index, step.name)
    label.Parent = sign

    pad.Touched:Connect(function(hit)
        local model = hit.Parent
        if not model or not model:IsA("Model") then return end
        local player = Players:GetPlayerFromCharacter(model)
        if player and (player:GetAttribute("BeaconCount") or 0) == index - 1 then
            player:SetAttribute("BeaconCount", index)
        end
    end)
    pad.Parent = workspace
end
