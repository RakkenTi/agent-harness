-- Signal Relay. This ledger only exists in the Studio test server.
local Demo = {}
function Demo.new(count, seed, fault)
    local match = { slots = {}, started = false, fault = fault }
    for slot = 1, count do
        match.slots[slot] = {
            team = (slot + seed) % 2 == 0 and "Amber" or "Jet",
            joined = false,
            left = false,
            spectator = false,
            hits = 0,
            cells = 0,
            xp = 0,
            coins = 0,
            claimed = false,
        }
    end
    function match:join(slot)
        local record = self.slots[slot]
        if record.joined or self.started then
            return false
        end
        record.joined = true
        return true
    end
    function match:start()
        for _, record in ipairs(self.slots) do
            if not record.joined then
                return false
            end
        end
        self.started = true
        return true
    end
    function match:step(slot, phase)
        local record = self.slots[slot]
        if not self.started or record.left or not record.joined then
            return false
        end
        if phase == "combat" then
            record.hits += 1
        elseif phase == "inventory" then
            record.cells += 1
        elseif phase == "progression" then
            record.xp += 25
        elseif phase == "leave" then
            record.left = true
        elseif phase == "rewards" then
            if record.claimed and not self.fault then
                return false
            end
            record.claimed = true
            record.coins += 10
        else
            return false
        end
        return true
    end
    function match:resume(slot)
        local record = self.slots[slot]
        if not record.left or record.spectator then
            return false
        end
        -- A returning seat can watch the match without becoming eligible again.
        record.spectator = true
        return true
    end
    function match:settle()
        for slot in ipairs(self.slots) do
            self:step(slot, "rewards")
            self:step(slot, "rewards") -- intentionally replay the same event
        end
    end
    return match
end
return Demo
