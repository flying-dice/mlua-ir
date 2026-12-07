// ===== @demo/pong =====

/** A ball in play. */
interface demo_pong_Ball {
  /** How fast it goes. */
  speed: number
}

declare module "@demo/pong" {
  /** The ball once `paddle` has hit it: as fast as the paddle is strong. */
  export function bounce(this: void, paddle: demo_ping_Paddle): demo_pong_Ball
  export type Ball = demo_pong_Ball
}
