--!strict
-- A scoped module's definitions file is checked as the declarations are: `@demo/greet` has no error of kind
-- "missing".
local greet = require("@demo/greet")
local _, err = greet.hello("")
if err ~= nil and err.kind == "missing" then
	print("unreachable")
end
