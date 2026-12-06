// ===== @demo/greet =====

/** The kinds of `demo_greet_GreetError`. */
type demo_greet_GreetErrorKind = "nobody"

/** Why there is no greeting. */
type demo_greet_GreetError =
  /** The name is empty. */
  | { kind: "nobody"; message: string; op: string }

/** How many greetings were given. Clones share one count. */
interface demo_greet_Tally {
  /** The count so far. */
  readonly count: number
  /** Count one more; the new count. */
  add(): number
}

/** The statics of `demo_greet_Tally`. */
interface demo_greet_TallyStatics {
  /**
   * A tally at 0.
   *
   * ```luau
   * local tally = greet.Tally.new()
   * assert(tally:add() == 1 and typeof(tally) == "demo_greet_Tally")
   * ```
   */
  "new"(this: void): demo_greet_Tally
}

declare module "@demo/greet" {
  export const Tally: demo_greet_TallyStatics
  /**
   * A greeting for `name`.
   *
   * ```luau
   * assert(greet.hello("ada") == "hello, ada")
   * local _, err = greet.hello("")
   * assert(err ~= nil and err.kind == "nobody")
   * ```
   */
  export function hello(this: void, name: string): LuaMultiReturn<[string, undefined] | [undefined, demo_greet_GreetError]>
  export type GreetError = demo_greet_GreetError
  export type Tally = demo_greet_Tally
}
