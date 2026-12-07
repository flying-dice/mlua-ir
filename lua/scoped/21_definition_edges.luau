--!strict
-- Modules that take each other's types (one of them also a type of `@shared/types`), a dotted name and a parameter
-- named `error`, each typed by its definitions file through its alias.
local ping = require("@demo/ping")
local pong = require("@demo/pong")
local shout = require("@demo/shout.v2")
local types = require("@shared/types")

local ball: pong.Ball = pong.bounce({ strength = 3 })
assert(ball.speed == 3)
local paddle: ping.Paddle = ping.hit(ball)
assert(paddle.strength == 6 and paddle.last ~= nil and paddle.last.speed == 3)
assert(shout.shout("careful") == "CAREFUL")
local spin: types.Spin = pong.spin(paddle)
assert(spin.turns == 6 and types.none().turns == 0)
