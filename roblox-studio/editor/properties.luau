-- Explicit property and constructor lists keep every edit inspectable.
local create = {
    Folder = true, Model = true, Part = true, WedgePart = true, TrussPart = true, SpawnLocation = true,
    Attachment = true, Beam = true, Trail = true, ParticleEmitter = true, Fire = true, Smoke = true, Sparkles = true,
    PointLight = true, SurfaceLight = true, SpotLight = true, Atmosphere = true, BloomEffect = true,
    DepthOfFieldEffect = true, ColorCorrectionEffect = true, SunRaysEffect = true, BlurEffect = true,
    Decal = true, Texture = true, Sound = true, Animation = true,
    ScreenGui = true, SurfaceGui = true, BillboardGui = true, Frame = true, TextLabel = true, TextButton = true,
    ImageLabel = true, ImageButton = true, ScrollingFrame = true, ViewportFrame = true,
    UIAspectRatioConstraint = true, UISizeConstraint = true, UITextSizeConstraint = true,
    UIListLayout = true, UIGridLayout = true, UIPadding = true, UICorner = true, UIStroke = true, UIScale = true,
    AnimationController = true, Animator = true, Motor6D = true, Bone = true, WeldConstraint = true,
    KeyframeSequence = true, Keyframe = true, Pose = true, KeyframeMarker = true,
    ModuleScript = true, Script = true, LocalScript = true,
}
local assetKeys = {AnimationId = true, SoundId = true, MeshId = true, Texture = true, Image = true,
    TextureID = true, TextureId = true, ColorMap = true, NormalMap = true, MetalnessMap = true, RoughnessMap = true}
local function keys(object)
    local list = {}
    local function add(names)
        for name in string.gmatch(names, "%S+") do
            if not table.find(list, name) then table.insert(list, name) end
        end
    end
    if object.Parent ~= game and object ~= game and object.ClassName ~= "Terrain" then add("Name") end
    if object:IsA("BasePart") and not object:IsA("Terrain") then
        add("Position Orientation Size Color Material Transparency Anchored CanCollide CanTouch CanQuery CastShadow Reflectance")
    end
    if object:IsA("Light") then add("Enabled Brightness Color Range Shadows") end
    if object:IsA("PostEffect") then add("Enabled") end
    if object:IsA("GuiObject") then
        add("Position Size AnchorPoint Visible Rotation ZIndex LayoutOrder BackgroundColor3 BackgroundTransparency BorderSizePixel ClipsDescendants AutomaticSize")
    end
    if object:IsA("LayerCollector") then add("Enabled ResetOnSpawn ZIndexBehavior") end
    if object:IsA("TextLabel") or object:IsA("TextButton") or object:IsA("TextBox") then
        add("Text TextSize TextColor3 TextScaled TextWrapped TextTransparency TextXAlignment TextYAlignment RichText")
    end
    if object:IsA("ImageLabel") or object:IsA("ImageButton") then add("Image ImageColor3 ImageTransparency ScaleType") end
    if object:IsA("BaseScript") then add("Enabled") end
    local byClass = {
        Part = "Shape", MeshPart = "MeshId TextureID", SpecialMesh = "MeshId TextureId Scale Offset MeshType",
        Model = "Pivot", Decal = "Texture Color3 Transparency Face", Texture = "Texture Color3 Transparency Face StudsPerTileU StudsPerTileV",
        SurfaceAppearance = "ColorMap NormalMap MetalnessMap RoughnessMap",
        Sound = "SoundId Looped PlaybackSpeed Volume RollOffMaxDistance RollOffMinDistance",
        Lighting = "ClockTime Brightness Ambient OutdoorAmbient ColorShift_Top ColorShift_Bottom FogColor FogStart FogEnd GlobalShadows ShadowSoftness EnvironmentDiffuseScale EnvironmentSpecularScale ExposureCompensation",
        Atmosphere = "Density Offset Color Decay Glare Haze", BloomEffect = "Intensity Size Threshold",
        DepthOfFieldEffect = "FarIntensity FocusDistance InFocusRadius NearIntensity",
        ColorCorrectionEffect = "Brightness Contrast Saturation TintColor", BlurEffect = "Size", SunRaysEffect = "Intensity Spread",
        SurfaceLight = "Angle Face", SpotLight = "Angle Face", Fire = "Enabled Color SecondaryColor Heat Size",
        Smoke = "Enabled Color RiseVelocity Size Opacity", Sparkles = "Enabled SparkleColor",
        ParticleEmitter = "Enabled Texture Rate Speed Lifetime SpreadAngle Acceleration Drag LightEmission LightInfluence Rotation RotSpeed EmissionDirection LockedToPart",
        Beam = "Enabled Texture Attachment0 Attachment1 Width0 Width1 CurveSize0 CurveSize1 TextureSpeed Segments LightEmission",
        Trail = "Enabled Texture Attachment0 Attachment1 Lifetime MinLength LightEmission",
        ScreenGui = "DisplayOrder IgnoreGuiInset ScreenInsets", ScrollingFrame = "CanvasSize AutomaticCanvasSize ScrollBarThickness",
        BillboardGui = "Size StudsOffset AlwaysOnTop MaxDistance", SurfaceGui = "Face CanvasSize PixelsPerStud SizingMode",
        UIAspectRatioConstraint = "AspectRatio AspectType DominantAxis", UITextSizeConstraint = "MinTextSize MaxTextSize",
        UISizeConstraint = "MinSize MaxSize", UIListLayout = "Padding FillDirection SortOrder HorizontalAlignment VerticalAlignment",
        UIGridLayout = "CellPadding CellSize FillDirection SortOrder FillDirectionMaxCells",
        UIPadding = "PaddingLeft PaddingRight PaddingTop PaddingBottom", UIScale = "Scale",
        UICorner = "CornerRadius", UIStroke = "Thickness Color Transparency Enabled",
        Attachment = "Position Orientation", Bone = "CFrame", Motor6D = "Part0 Part1 C0 C1 Enabled",
        WeldConstraint = "Part0 Part1 Enabled", Animation = "AnimationId", KeyframeSequence = "Loop Priority",
        Keyframe = "Time", Pose = "CFrame EasingDirection EasingStyle Weight", KeyframeMarker = "Value",
    }
    add(byClass[object.ClassName] or "")
    return list
end

local function property(object, key)
    local value = if key == "Pivot" then object:GetPivot() else object[key]
    local kind = typeof(value)
    local choices
    local function tuple(...)
        local items = {...}
        for i, n in ipairs(items) do
            requireThat(finite(n), "bounds")
            items[i] = string.format("%.9g", n)
        end
        return table.concat(items, ", ")
    end
    if key == "Part0" or key == "Part1" or key == "Attachment0" or key == "Attachment1" then
        kind = if key:sub(1,4) == "Part" then "BasePart" else "Attachment"
        value = if value then game:GetService("HttpService"):JSONEncode(location(value)) else "[]"
    elseif assetKeys[key] then kind = "asset"
    elseif kind == "Vector2" then value = tuple(value.X, value.Y)
    elseif kind == "Vector3" then value = tuple(value.X, value.Y, value.Z)
    elseif kind == "Color3" then value = tuple(value.R, value.G, value.B)
    elseif kind == "UDim" then value = tuple(value.Scale, value.Offset)
    elseif kind == "UDim2" then value = tuple(value.X.Scale, value.X.Offset, value.Y.Scale, value.Y.Offset)
    elseif kind == "CFrame" then
        local rx, ry, rz = value:ToOrientation()
        value = tuple(value.X, value.Y, value.Z, math.deg(rx), math.deg(ry), math.deg(rz))
    elseif kind == "NumberRange" then value = tuple(value.Min, value.Max)
    elseif kind == "EnumItem" then
        choices = {}
        for _, option in ipairs(value.EnumType:GetEnumItems()) do table.insert(choices, option.Name) end
        value = value.Name
    elseif kind == "number" then value = tuple(value)
    elseif kind ~= "string" and kind ~= "boolean" then return nil end
    local text = tostring(value)
    if #text > 2048 or string.find(text, "%z") then return nil end
    local locked = (object:IsA("MeshPart") and key == "MeshId") or object:IsA("SurfaceAppearance")
    return {key = key, kind = kind, value = text, choices = choices, locked = locked}
end

local function numbers(text, length)
    local list = {}
    for raw in string.gmatch(text .. ",", "(.-),") do
        local n = tonumber(raw)
        requireThat(finite(n), "number")
        table.insert(list, n)
    end
    requireThat(#list == length, "number")
    return table.unpack(list)
end
local function converted(object, item, text)
    requireThat(type(text) == "string" and #text <= 2048 and not string.find(text, "%z") and not item.locked, "value")
    local kind, key = item.kind, item.key
    if kind == "asset" then
        requireThat(text == "" or (#text <= 35 and text:match("^rbxassetid://[1-9]%d*$")), "asset")
        return text
    elseif kind == "Vector2" then return Vector2.new(numbers(text, 2))
    elseif kind == "Vector3" then return Vector3.new(numbers(text, 3))
    elseif kind == "Color3" then
        local r,g,b = numbers(text, 3)
        requireThat(math.min(r,g,b) >= 0 and math.max(r,g,b) <= 1, "color")
        return Color3.new(r,g,b)
    elseif kind == "UDim" then return UDim.new(numbers(text, 2))
    elseif kind == "UDim2" then return UDim2.new(numbers(text, 4))
    elseif kind == "CFrame" then
        local x,y,z,a,b,c = numbers(text, 6)
        return CFrame.new(x,y,z) * CFrame.fromOrientation(math.rad(a), math.rad(b), math.rad(c))
    elseif kind == "NumberRange" then return NumberRange.new(numbers(text, 2))
    elseif kind == "EnumItem" then
        requireThat(table.find(item.choices, text), "value")
        return object[key].EnumType[text]
    elseif kind == "number" then return numbers(text, 1)
    elseif kind == "boolean" then
        requireThat(text == "true" or text == "false", "value")
        return text == "true"
    elseif kind == "BasePart" or kind == "Attachment" then
        local path = game:GetService("HttpService"):JSONDecode(text)
        requireThat(type(path) == "table" and #path <= 32, "value")
        if #path == 0 then return nil end
        local ref = find(path)
        requireThat(ref:IsA(kind) and ref:IsDescendantOf(workspace), "value")
        return ref
    end
    requireThat(kind == "string", "value")
    if key == "Name" then
        requireThat(#text > 0 and #text <= 120 and not text:find("%c") and not child(object.Parent, text), "name")
    end
    return text
end
