--!strict
local greet = require("@demo/greet")
local tally = greet.Tally.new()
assert(tally:add() == 1 and typeof(tally) == "demo_greet_Tally")
