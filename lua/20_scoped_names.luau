--!strict
local greet = require("@demo/greet")

local text, err = greet.hello("ada")
assert(err == nil and text == "hello, ada")

local _, nobody: demo_greet_GreetError? = greet.hello("")
assert(nobody ~= nil and nobody.kind == "nobody")

local tally: demo_greet_Tally = greet.Tally.new()
assert(tally:add() == 1 and tally:add() == 2 and tally.count == 2)
assert(typeof(tally) == "demo_greet_Tally")
