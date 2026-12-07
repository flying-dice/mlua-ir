--!strict
local blob = require("std:blob")
assert(blob.length(buffer.create(4)) == 4)
