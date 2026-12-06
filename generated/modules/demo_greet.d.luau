-- ===== @demo/greet =====

--- The kinds of `demo_greet_GreetError`.
export type demo_greet_GreetErrorKind = "nobody"

--- Why there is no greeting.
export type demo_greet_GreetError =
	--- The name is empty.
	{ kind: "nobody", message: string, op: string }

--- How many greetings were given. Clones share one count.
declare extern type demo_greet_Tally with
	--- The count so far. Read-only.
	count: number
	--- Count one more; the new count.
	add: (self: demo_greet_Tally) -> number
end

--- The statics of `demo_greet_Tally`.
export type demo_greet_TallyStatics = {
	--- A tally at 0.
	---
	--- ```luau
	--- local tally = greet.Tally.new()
	--- assert(tally:add() == 1 and typeof(tally) == "demo_greet_Tally")
	--- ```
	new: () -> demo_greet_Tally,
}

export type demo_greet = {
	Tally: demo_greet_TallyStatics,
	--- A greeting for `name`.
	---
	--- ```luau
	--- assert(greet.hello("ada") == "hello, ada")
	--- local _, err = greet.hello("")
	--- assert(err ~= nil and err.kind == "nobody")
	--- ```
	hello: (name: string) -> (string?, demo_greet_GreetError?),
}
