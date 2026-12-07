// ===== module =====

/** How well a paddle holds a ball. */
interface module_Grip {
  /** What the speed is multiplied by. */
  factor: number
}

declare module "module" {
  /** The grip of a paddle that holds a ball as it comes. */
  export function plain(this: void): module_Grip
  export type Grip = module_Grip
}
