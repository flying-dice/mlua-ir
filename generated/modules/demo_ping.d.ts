// ===== @demo/ping =====

/** A paddle, and the ball it last hit. */
interface demo_ping_Paddle {
  /** How hard it hits. */
  strength: number
  /** The ball it last hit. */
  last?: demo_pong_Ball
}

declare module "@demo/ping" {
  /**
   * The paddle once it has hit `ball`: twice as strong as the ball was fast.
   *
   * ```luau
   * local paddle = ping.hit({ speed = 2 })
   * assert(paddle.strength == 4 and paddle.last ~= nil and paddle.last.speed == 2)
   * ```
   */
  export function hit(this: void, ball: demo_pong_Ball): demo_ping_Paddle
  export type Paddle = demo_ping_Paddle
}
