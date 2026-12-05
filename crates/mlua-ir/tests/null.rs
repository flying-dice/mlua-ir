//! `mlua_ir::Null` as a module constant: the null light userdata, declared `unknown` with its reason.

#[mlua_ir::module("test:nulls")]
pub mod nulls {
    /// The null value, as a decoder returns it.
    #[allow(non_upper_case_globals)]
    pub const null: mlua_ir::Null = mlua_ir::Null;
}

#[test]
fn null_is_the_null_light_userdata() {
    let lua = mlua::Lua::new();
    let module = nulls::__mlua_ir_install(&lua).expect("the module installs");
    let null: mlua::Value = module.get("null").expect("the constant");
    assert_eq!(null, mlua::Value::NULL);
    lua.globals().set("nulls", module).unwrap();
    let checked: (bool, bool, String) = lua
        .load("return nulls.null == nulls.null, nulls.null ~= nil, type(nulls.null)")
        .eval()
        .expect("the script runs");
    assert_eq!(checked, (true, true, "userdata".to_owned()));
}

#[test]
fn null_is_declared_unknown_with_its_reason() {
    let ir = mlua_ir::schema("test");
    let module = ir.modules.iter().find(|m| m.name == "test:nulls").expect("the module is in the schema");
    let constant = module.constants.iter().find(|c| c.name == "null").expect("the constant is declared");
    assert_eq!(constant.ty, mlua_ir::ir::Ty::Unknown { reason: mlua_ir::Null::REASON.to_owned() });
    assert_eq!(constant.doc.as_deref(), Some("The null value, as a decoder returns it."));
}
