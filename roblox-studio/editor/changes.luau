local function changes(r)
    editOnly()
    local item = r.edit
    local node = find(item.path)
    requireThat(node ~= game and node.ClassName == item.class, "stale")
    -- One review corresponds to exactly one recorded Studio edit.
    local checked = r.op == "apply"
    local function change(label, before, after, reversible, commit)
        requireThat(before ~= after, "unchanged")
        if not checked then
            return {label = label, before = before, after = after, reversible = reversible}
        end
        requireThat(r.before == before, "stale")
        return record(label, commit)
    end
    if item.kind == "set" then
        requireThat(table.find(keys(node), item.key), "value")
        local prop = requireThat(property(node, item.key), "value")
        requireThat(item.expected == prop.value, "stale")
        local nextValue = converted(node, prop, item.value)
        return change("Set " .. item.key, prop.value, item.value, true, function()
            requireThat(find(item.path) == node and property(node, item.key).value == item.expected, "stale")
            if item.key == "Pivot" then node:PivotTo(nextValue) else node[item.key] = nextValue end
            local actual = property(node, item.key)
            return {path = location(node), actual = actual.value}
        end)
    elseif item.kind == "source" then
        requireThat(scriptType(node), "class")
        local editor = game:GetService("ScriptEditorService")
        local before = editor:GetEditorSource(node)
        requireThat(item.expected == before, "stale")
        requireThat(#before <= 65536 and #item.value <= 65536, "size")
        return change("Edit Luau source", before, item.value, true, function()
            local accepted = false
            editor:UpdateSourceAsync(node, function(current)
                accepted = current == before and find(item.path) == node
                return if accepted then item.value else nil
            end)
            requireThat(accepted and editor:GetEditorSource(node) == item.value, "stale")
            return {path = location(node), actual = item.value}
        end)
    elseif item.kind == "create" then
        requireThat(create[item.childClass] and #item.name > 0 and #item.name <= 120 and
            not item.name:find("%c") and not child(node, item.name), "name")
        return change("Create " .. item.childClass, "Absent", item.name, false, function()
            requireThat(find(item.path) == node and not child(node, item.name), "stale")
            local new = Instance.new(item.childClass)
            new.Name = item.name
            if new:IsA("BasePart") then new.Anchored = true end
            if new:IsA("BaseScript") then new.Enabled = false end
            if new:IsA("GuiObject") then new.Size = UDim2.fromScale(0.5, 0.1) end
            if new:IsA("TextLabel") or new:IsA("TextButton") then new.TextScaled = true end
            if new:IsA("Keyframe") then requireThat(node:IsA("KeyframeSequence"), "class") end
            if new:IsA("Pose") then requireThat(node:IsA("Keyframe") or node:IsA("Pose"), "class") end
            new.Parent = node
            return {path = location(new), actual = item.name}
        end)
    elseif item.kind == "organize" then
        local folder = find(item.destination)
        requireThat(folder:IsA("Folder") and (folder:IsDescendantOf(game:GetService("ReplicatedStorage")) or
            folder:IsDescendantOf(game:GetService("ServerStorage"))), "class")
        requireThat(node:IsA("Animation") or node:IsA("Sound") or node:IsA("Decal") or
            node:IsA("SpecialMesh") or node:IsA("ImageLabel"), "class")
        requireThat(#node:GetChildren() == 0 and not child(folder, node.Name), "name")
        return change("Move asset", table.concat(item.path, " / "), table.concat(item.destination, " / "), false, function()
            requireThat(find(item.path) == node and find(item.destination) == folder and not child(folder, node.Name), "stale")
            node.Parent = folder
            return {path = location(node), actual = node.Name}
        end)
    elseif item.kind == "terrain" then
        requireThat(node:IsA("Terrain"), "class")
        local material = requireThat(Enum.Material[item.material], "value")
        local center = Vector3.new(numbers(item.position, 3))
        local size = Vector3.new(numbers(item.size, 3))
        for _, n in ipairs({size.X, size.Y, size.Z}) do
            requireThat(n >= 4 and n <= 64 and n % 4 == 0, "bounds")
        end
        local region = Region3.new(center - size/2, center + size/2):ExpandToGrid(4)
        local materials, density = node:ReadVoxels(region, 4)
        for i, rows in ipairs(density) do
            for j, cells in ipairs(rows) do
                for k, amount in ipairs(cells) do
                    requireThat(amount == 0 and materials[i][j][k] == Enum.Material.Air, "occupied")
                end
            end
        end
        return change("Fill empty terrain", "Empty", item.material .. " at " .. item.position .. " · " .. item.size, false, function()
            node:FillBlock(CFrame.new(center), size, material)
            return {path = item.path, actual = item.material}
        end)
    end
    error("AH/operation", 0)
end
