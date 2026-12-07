// ===== @shared/types =====

/** How a ball spins. */
interface shared_types_Spin {
  /** Turns a second. */
  turns: number
}

declare module "@shared/types" {
  /** No spin at all. */
  export function none(this: void): shared_types_Spin
  export type Spin = shared_types_Spin
}
