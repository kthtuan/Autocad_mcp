//! Shared data contracts, IPC protocol envelopes, CAD primitives, and KTS Data
//! cross-application architectural object schemas for `MCP_AutoCAD`.

pub mod cad;
pub mod error;
pub mod kts;
pub mod protocol;

pub use cad::*;
pub use error::*;
pub use kts::*;
pub use protocol::*;

/// Current IPC bridge protocol version negotiated between Rust Core and C# Bridge.
pub const BRIDGE_PROTOCOL_VERSION: u32 = 1;

/// Maximum framed payload size (32 MiB) allowed across the Named Pipe transport.
pub const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
