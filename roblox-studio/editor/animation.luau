local function animate(r)
    requireThat(game:GetService("RunService"):IsRunning(), "play")
    local animator = find(r.path)
    requireThat(animator:IsA("Animator") and animator:IsDescendantOf(workspace), "class")
    if r.action == "load" then
        local animation = Instance.new("Animation")
        if r.sequence then
            local sequence = find(r.sequence)
            requireThat(sequence:IsA("KeyframeSequence") and #sequence:GetKeyframes() > 0, "class")
            animation.AnimationId = game:GetService("KeyframeSequenceProvider"):RegisterKeyframeSequence(sequence)
        else
            requireThat(r.asset:match("^rbxassetid://[1-9]%d*$") and #r.asset <= 32, "asset")
            animation.AnimationId = r.asset
        end
        local track = animator:LoadAnimation(animation)
        track.Looped = r.loop
        track:Play(0.1, 1, r.speed)
        return {id = animation.AnimationId, started = true}
    end
    local current
    for _, track in ipairs(animator:GetPlayingAnimationTracks()) do
        if track.Animation.AnimationId == r.id then
            requireThat(not current, "ambiguous")
            current = track
        end
    end
    requireThat(current, "missing")
    if r.action == "stop" then current:Stop(0.1)
    elseif r.action == "speed" then current:AdjustSpeed(r.speed)
    elseif r.action == "seek" then
        requireThat(r.time <= current.Length, "bounds")
        current.TimePosition = r.time
    else error("AH/operation", 0) end
    return {id = r.id, updated = true}
end
