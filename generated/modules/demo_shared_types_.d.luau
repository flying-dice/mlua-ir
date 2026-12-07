-- ===== @demo/shared_types_ =====

export type demo_shared_types_ = {
	--- The spin a ball gets at `speed` from a paddle of `grip`: a turn a second for each unit of both.
	spun: (speed: number, grip: module_Grip) -> shared_types_Spin,
}
