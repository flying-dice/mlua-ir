// ===== @demo/pong =====

/** A ball in play. */
interface demo_pong_Ball {
  /** How fast it goes. */
  speed: number
}

declare module "@demo/pong" {
  /** The ball once `paddle` has hit it: as fast as the paddle is strong. */
  export function bounce(this: void, paddle: demo_ping_Paddle): demo_pong_Ball
  /**
   * The spin `paddle` puts on a ball: a turn a second for each unit of strength. Its type is one of
   * `@shared/types`, whose file pong's requires as `shared_types`: the shared file of ping's and pong's types is
   * required under another name.
   */
  export function spin(this: void, paddle: demo_ping_Paddle): shared_types_Spin
  export type Ball = demo_pong_Ball
}
