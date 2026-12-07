--!strict
local ping = require("@demo/ping")
local paddle = ping.hit({ speed = 2 })
assert(paddle.strength == 4 and paddle.last ~= nil and paddle.last.speed == 2)
