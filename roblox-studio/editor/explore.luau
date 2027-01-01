local function explore(r)
    local node = find(r.path)
    if r.op == "browse" or r.op == "search" or r.op == "assets" then
        local results, count, scanned, clipped = {}, 0, 0, false
        local needle = string.lower(r.filter or "")
        local function emit(object, ref)
            count += 1
            if count > r.offset and #results < 20 then
                local entry = instance(object)
                if ref then entry.reference = ref end
                table.insert(results, entry)
            end
        end
        local function visit(parent, depth)
            for _, object in ipairs(parent:GetChildren()) do
                if scanned >= 8000 or count > r.offset + 20 then clipped = true break end
                if not allowed(object) then continue end
                scanned += 1
                if #object.Name == 0 or #object.Name > 160 or string.find(object.Name, "%c") then
                    clipped = true
                    continue
                end
                if r.op == "assets" then
                    for _, key in ipairs(keys(object)) do
                        if assetKeys[key] then
                            local ok, ref = pcall(function() return object[key] end)
                            if ok and type(ref) == "string" and #ref <= 512 and #ref > 0 and
                                string.find(string.lower(object.Name .. " " .. ref), needle, 1, true) then
                                emit(object, {key = key, value = ref})
                            end
                        end
                    end
                elseif string.find(string.lower(object.Name .. " " .. object.ClassName), needle, 1, true) then
                    emit(object)
                end
                if r.op ~= "browse" and depth < 32 then visit(object, depth + 1) end
            end
        end
        visit(node, #r.path + 1)
        return {items = results, more = count > r.offset + 20, limited = clipped and count <= r.offset + 20, scanned = scanned}
    end
    if r.op == "inspect" then
        local data = instance(node)
        data.properties = {}
        data.script = scriptType(node)
        for _, key in ipairs(keys(node)) do
            local ok, item = pcall(property, node, key)
            if ok and item then table.insert(data.properties, item) end
        end
        if node:IsA("Animator") then
            data.tracks = {}
            for _, track in ipairs(node:GetPlayingAnimationTracks()) do
                if #data.tracks >= 32 then break end
                table.insert(data.tracks, {id = track.Animation.AnimationId, name = track.Name,
                    length = track.Length, time = track.TimePosition, speed = track.Speed, playing = track.IsPlaying})
            end
        end
        return data
    end
    if r.op == "source" then
        editOnly()
        requireThat(scriptType(node), "class")
        local text = game:GetService("ScriptEditorService"):GetEditorSource(node)
        requireThat(#text <= 65536, "size")
        return {source = text, class = node.ClassName}
    end
    error("AH/operation", 0)
end
