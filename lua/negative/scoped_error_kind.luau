--!strict
-- A scoped module's types are declared under its name without the `@`, and still checked: `@demo/greet` has no
-- error of kind "missing".
local greet = require("@demo/greet")
local _, err = greet.hello("")
if err ~= nil and err.kind == "missing" then
	print("unreachable")
end
