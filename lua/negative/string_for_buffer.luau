--!strict
-- `length` takes a buffer, and only a buffer: a string is refused.
local blob = require("std:blob")
print(blob.length("abc"))
