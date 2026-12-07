-- ===== @demo/pong =====

--- A ball in play.
export type demo_pong_Ball = {
	--- How fast it goes.
	speed: number,
}

export type demo_pong = {
	--- The ball once `paddle` has hit it: as fast as the paddle is strong.
	bounce: (paddle: demo_ping_Paddle) -> demo_pong_Ball,
	--- The spin `paddle` puts on a ball: a turn a second for each unit of strength. Its type is one of
	--- `@shared/types`, whose file pong's requires as `shared_types`: the shared file of ping's and pong's types is
	--- required under another name.
	spin: (paddle: demo_ping_Paddle) -> shared_types_Spin,
}
