// LANG-VIEW-BLUEPRINTS negative fixture: a component call is a Region slot
// in the View IR/blueprint (§6.3). Here the region's props are wrong on
// both sides of the handshake: an attribute the component's props struct
// does not declare, and the one required prop left out. Both are real
// errors from the region lowering, never a silently dropped prop.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-VIEW-BLUEPRINTS, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct CardProps {
    label: String,
}
fn Card(_p: CardProps) -> String {
    <p>"card"</p>
}
fn main() {
    let _view = <Card caption={"x"}/>; //~ ERROR unknown prop `caption`
    //~| ERROR missing prop(s) `label`
}
