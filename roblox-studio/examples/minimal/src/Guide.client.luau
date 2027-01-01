local player = game:GetService("Players").LocalPlayer
local trail = require(game:GetService("ReplicatedStorage"):WaitForChild("Trail"))
local gui = Instance.new("ScreenGui")
gui.Name = "BeaconGuide"
gui.ResetOnSpawn = false

local hint = Instance.new("TextLabel")
hint.AnchorPoint = Vector2.new(0.5, 0)
hint.Position = UDim2.new(0.5, 0, 0, 16)
hint.Size = UDim2.new(0.86, 0, 0, 44)
hint.BackgroundColor3 = Color3.fromRGB(17, 28, 44)
hint.Font = Enum.Font.GothamBold
hint.TextSize = 18
hint.Parent = gui
Instance.new("UICorner", hint)
local bounds = Instance.new("UISizeConstraint")
bounds.MaxSize = Vector2.new(340, 44)
bounds.Parent = hint

local function update()
    local count = player:GetAttribute("BeaconCount") or 0
    local nextStep = trail[count + 1]
    hint.TextColor3 = nextStep and nextStep.color or Color3.fromRGB(255, 255, 255)
    hint.Text = nextStep and string.format("%d / %d   Walk to %s", count, #trail, nextStep.name)
        or "All beacons reached!"
end

player:GetAttributeChangedSignal("BeaconCount"):Connect(update)
update()
gui.Parent = player:WaitForChild("PlayerGui")
