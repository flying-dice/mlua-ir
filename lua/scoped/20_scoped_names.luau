--!strict
-- A scoped module is typed by its definitions file, reached through the alias `demo`
-- (`.luaurc`: "demo": "../../generated/definitions/demo"): its types are the file's exports.
local greet = require("@demo/greet")

local text, err = greet.hello("ada")
assert(err == nil and text == "hello, ada")

local _, nobody: greet.GreetError? = greet.hello("")
assert(nobody ~= nil and nobody.kind == "nobody")
local kind: greet.GreetErrorKind = "nobody"
assert(kind == nobody.kind)

local tally: greet.Tally = greet.Tally.new()
assert(tally:add() == 1 and tally:add() == 2 and tally.count == 2)
-- a userdata is a table type in a definitions file, so `typeof(x) == "..."` does not narrow; it is still its name
local name: string = typeof(tally)
assert(name == "demo_greet_Tally")
