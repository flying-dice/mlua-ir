// ===== @demo/shared_types_ =====

declare module "@demo/shared_types_" {
  /** The spin a ball gets at `speed` from a paddle of `grip`: a turn a second for each unit of both. */
  export function spun(this: void, speed: number, grip: module_Grip): shared_types_Spin
}
