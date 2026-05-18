//! Test harness for kasane wasm plugin renderers.
//!
//! See README.md and `docs/plans/kasane-plugin-test-utils.md`.

mod session;

pub use session::TestSession;

pub use kasane_core::plugin::{
    AnnotateContext, ChannelValue, DisplayDirective,
    Effects, LineAnnotation,
};

/// Dirty-flag constants matching the kasane-plugin-sdk values that
/// plugin code under test was written against. Tests pass these to
/// `TestSession::notify_state_changed`; the harness converts to the
/// host-side `DirtyFlags` internally.
pub mod dirty {
    pub const BUFFER_CONTENT: u16 = 1 << 0;
    pub const STATUS: u16 = 1 << 1;
    pub const PLUGIN_STATE: u16 = 1 << 2;
    pub const SELECTIONS: u16 = 1 << 3;
    pub const MODE: u16 = 1 << 4;
    pub const OPTIONS: u16 = 1 << 5;
    pub const BUFFER_CURSOR: u16 = 1 << 6;
    pub const ALL: u16 = u16::MAX;
}
