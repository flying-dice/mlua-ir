-- ===== module =====

--- How well a paddle holds a ball.
export type module_Grip = {
	--- What the speed is multiplied by.
	factor: number,
}

export type module = {
	--- The grip of a paddle that holds a ball as it comes.
	plain: () -> module_Grip,
}
