//! SCROLL-LAG-2 A2b: gradients baked into textures (plan: docs/diagnostics/2026-12-11/GRADIENT_DRAW_PATH.md).

/// Texels a frame may bake for first-time static gradients (`MeshCache`'s vertex budget, for bakes).
pub(crate) const GRADIENT_BAKE_BUDGET_TEXELS: u64 = 400_000;
/// Texels of a coarse stand-in bake for a gradient past the budget, drawn until its fine bake.
pub(crate) const GRADIENT_COARSE_TEXELS: u64 = 4_096;
