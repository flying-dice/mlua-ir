--!strict
local greet = require("@demo/greet")
assert(greet.hello("ada") == "hello, ada")
local _, err = greet.hello("")
assert(err ~= nil and err.kind == "nobody")
