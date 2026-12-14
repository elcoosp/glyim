#[unsafe(no_mangle)]
pub extern "C" fn glyim_scenario_claimed(size: usize) -> usize {
    size
}

#[unsafe(no_mangle)]
pub extern "C" fn glyim_scenario_orphan(size: usize) -> usize {
    size
}
