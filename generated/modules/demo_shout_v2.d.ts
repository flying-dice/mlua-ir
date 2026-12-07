// ===== @demo/shout.v2 =====

declare module "@demo/shout.v2" {
  /**
   * `error`, shouted. The module is `shout_v2` in its definitions file and its examples: its name's last part,
   * as an identifier.
   *
   * ```luau
   * assert(shout_v2.shout("careful") == "CAREFUL")
   * ```
   */
  export function shout(this: void, error: string): string
}
