use num_bigint::BigInt;
use win32wasmify::effects::Analysis;
use win32wasmify::execute::Machine;
use win32wasmify::model::Program;
use win32wasmify::value::Value;

const MODEL: &str = r#"
union zchoice { zLeft: %i, zRight: %i }
val zchoose : (%bool) -> %i
fn zchoose(zcondition) {
    zvalue : %union zchoice;
    jump zcondition goto 4;
    zvalue = zRight(41);
    goto 5;
    zvalue = zLeft(17);
    jump zvalue is zLeft goto 8;
    return = zvalue as zLeft;
    end;
    return = zvalue as zRight;
    end;
}
register zstate : %i
val zwrite : (%i) -> %unit
fn zwrite(zvalue) {
    zstate = zvalue;
    end;
}
val zouter : (%i) -> %unit
fn zouter(zvalue) {
    zu : %unit;
    zu = zwrite(zvalue);
    end;
}
"#;

#[test]
fn list_storage_starts_at_nil_while_scalar_reads_require_initialization() {
    let program = Program::parse(
        r#"
val zcons = "cons" : (%i, %list(%i)) -> %list(%i)
val zliteral : (%unit) -> %list(%i)
fn zliteral(zignored) {
    zitems : %list(%i);
    zitems = zcons(37, zitems);
    zitems = zcons(13, zitems);
    return = zitems;
    end;
}
val zbad : (%unit) -> %i
fn zbad(zignored) {
    zunset : %i;
    return = zunset;
    end;
}
"#,
    )
    .unwrap();
    let mut machine = Machine::new(&program).unwrap();
    assert_eq!(
        machine.call_checked("literal", vec![Value::Unit]).unwrap(),
        Value::List(vec![Value::Integer(13.into()), Value::Integer(37.into())])
    );
    assert!(
        matches!(machine.call_checked("bad", vec![Value::Unit]).unwrap_err().kind, win32wasmify::execute::FailureKind::InvalidModel(message) if message.contains("read before initialization"))
    );
}

#[test]
fn jib_constructor_test_uses_mismatch_polarity() {
    let program = Program::parse(MODEL).unwrap();
    let mut machine = Machine::new(&program).unwrap();
    assert_eq!(
        machine
            .call_checked("choose", vec![Value::Bool(true)])
            .unwrap(),
        Value::Integer(17.into())
    );
    assert_eq!(
        machine
            .call_checked("choose", vec![Value::Bool(false)])
            .unwrap(),
        Value::Integer(41.into())
    );
}

#[test]
fn transitive_state_effects_reach_callers() {
    let program = Program::parse(MODEL).unwrap();
    let analysis = Analysis::compute(&program);
    let state = program.find("state").unwrap();
    let outer = program.find("outer").unwrap();
    let choose = program.find("choose").unwrap();
    assert!(analysis.effects[&outer].writes_state.contains(&state));
    assert!(!analysis.effects[&choose].writes_state.contains(&state));
    let mut machine = Machine::new(&program).unwrap();
    let value = Value::Integer((BigInt::from(1) << 200u32) + 7);
    machine.call_checked("outer", vec![value.clone()]).unwrap();
    assert_eq!(machine.globals[&state], value);
}

#[test]
fn invalid_jump_is_rejected_before_control_flow_lowering() {
    let program = Program::parse("val zbad : (%unit) -> %unit fn zbad(zu) { goto 1; }").unwrap();
    let function = &program.functions[&program.find("bad").unwrap()];
    assert!(win32wasmify::cfg::ControlFlow::build(&function.body).is_err());
}
