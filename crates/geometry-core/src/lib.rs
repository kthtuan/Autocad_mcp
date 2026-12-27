//! Deterministic 2D/3D CAD geometry primitives, measurements, WCS/UCS
//! coordinate transforms, and fast spatial QA checks (duplicates, gaps, large coordinates).

pub mod analysis;
pub mod metrics;
pub mod transform;

pub use analysis::*;
pub use metrics::*;
pub use transform::*;

/// Default geometric comparison tolerance (in drawing units, e.g. 1e-6 mm).
pub const DEFAULT_EPSILON: f64 = 1e-6;
