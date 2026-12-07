-- ===== @demo/pong =====

--- A ball in play.
export type demo_pong_Ball = {
	--- How fast it goes.
	speed: number,
}

export type demo_pong = {
	--- The ball once `paddle` has hit it: as fast as the paddle is strong.
	bounce: (paddle: demo_ping_Paddle) -> demo_pong_Ball,
}
