--!strict
local blob = require("std:blob")
local data = assert(blob.hex_buffer("00ff61"))
assert(buffer.len(data) == 3 and buffer.readu8(data, 1) == 255)
assert(buffer.tostring(data) == "\0\255a")
