-- Example Hyprland config (generic fixture)
local mod = require("example.keys")
require("example.rules")

hl.exec_cmd("example-bar --flag value")

hl.on("hyprland.start", function()
    hl.exec_cmd("env FOO=bar example-shell -c demo -n")
    hl.exec_cmd("bash -c 'sleep 2; exec example-daemon --quiet'")
    hl.exec_cmd("sh -c '[ -x \"$HOME/bin/example-tool\" ] && exec \"$HOME/bin/example-tool\"'")
    -- hl.exec_cmd("example-old-thing")
    hl.exec_cmd("pkill example-dup; example-dup --fresh")
    hl.exec_cmd(build_command("x"))
    hl.exec_cmd('example-single "quoted arg"')
end)

--[[
hl.exec_cmd("example-in-block")
]]
hl.exec_cmd("example-last")
