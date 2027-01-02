//! Deterministic 2D/3D CAD geometry primitives, measurements, WCS/UCS/OCS
//! coordinate transforms, 2D CAD editing operations (offset, trim, extend, join,
//! split, intersections), and R-tree powered topology & gap analysis.

pub mod analysis;
pub mod arch_drafting;
pub mod clusters;
pub mod metrics;
pub mod narrow_phase;
pub mod ops;
pub mod placement;
pub mod polygon_bool;
pub mod topology;
pub mod transform;
pub mod vn_text;

pub use analysis::*;
pub use arch_drafting::*;
pub use clusters::*;
pub use metrics::*;
pub use narrow_phase::*;
pub use ops::*;
pub use placement::*;
pub use polygon_bool::*;
pub use topology::*;
pub use transform::*;
pub use vn_text::*;

/// Default geometric comparison tolerance (in drawing units, e.g. 1e-6 mm).
pub const DEFAULT_EPSILON: f64 = 1e-6;
