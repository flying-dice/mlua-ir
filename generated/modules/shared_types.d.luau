-- ===== @shared/types =====

--- How a ball spins.
export type shared_types_Spin = {
	--- Turns a second.
	turns: number,
}

export type shared_types = {
	--- No spin at all.
	none: () -> shared_types_Spin,
}
