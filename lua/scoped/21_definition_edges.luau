--!strict
-- Modules that take each other's types (one of them also a type of `@shared/types`), a dotted name, a parameter
-- named `error`, and a module whose table has the name a shared file it never requires would have, each typed by its
-- definitions file through its alias.
local ping = require("@demo/ping")
local pong = require("@demo/pong")
local shout = require("@demo/shout.v2")
local types = require("@shared/types")
local spun = require("@demo/shared_types_")

local ball: pong.Ball = pong.bounce({ strength = 3 })
assert(ball.speed == 3)
local paddle: ping.Paddle = ping.hit(ball)
assert(paddle.strength == 6 and paddle.last ~= nil and paddle.last.speed == 3)
assert(shout.shout("careful") == "CAREFUL")
local spin: types.Spin = pong.spin(paddle)
assert(spin.turns == 6 and types.none().turns == 0)
local spun_spin: types.Spin = spun.spun(2, { factor = 3 })
assert(spun_spin.turns == 6)
