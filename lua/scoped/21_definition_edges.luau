--!strict
-- Modules that take each other's types, a dotted name and a parameter named `error`, each typed by its definitions
-- file through the alias `demo`.
local ping = require("@demo/ping")
local pong = require("@demo/pong")
local shout = require("@demo/shout.v2")

local ball: pong.Ball = pong.bounce({ strength = 3 })
assert(ball.speed == 3)
local paddle: ping.Paddle = ping.hit(ball)
assert(paddle.strength == 6 and paddle.last ~= nil and paddle.last.speed == 3)
assert(shout.shout("careful") == "CAREFUL")
