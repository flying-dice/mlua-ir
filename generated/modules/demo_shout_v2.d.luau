-- ===== @demo/shout.v2 =====

export type demo_shout_v2 = {
	--- `error`, shouted. The module is `shout_v2` in its definitions file and its examples: its name's last part,
	--- as an identifier.
	---
	--- ```luau
	--- assert(shout_v2.shout("careful") == "CAREFUL")
	--- ```
	shout: (error: string) -> string,
}
