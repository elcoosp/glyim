use glyim_core::primitives::TargetInfo;
use glyim_layout::LayoutComputer;
use glyim_layout::SimpleLayoutComputer;
use glyim_type::{Ty, TyCtx};

/// `assert_layout`.
pub fn assert_layout(ctx: &TyCtx, ty: Ty, expected_size: u64, expected_align: u64) {
    let computer = SimpleLayoutComputer::new(ctx, TargetInfo::x86_64());
    let result = computer.layout_of(ty);
    assert!(
        result.is_ok(),
        "layout computation failed: {:?}",
        result.as_ref().err()
    );
    let Ok(layout) = result else {
        return;
    };
    assert_eq!(
        layout.size.as_u64(),
        expected_size,
        "layout size mismatch: expected {}, got {}",
        expected_size,
        layout.size.as_u64()
    );
    assert_eq!(
        layout.align.as_u64(),
        expected_align,
        "layout align mismatch: expected {}, got {}",
        expected_align,
        layout.align.as_u64()
    );
}
