//! Re-export of the agent frame renderer, now in `bae-headless`.
//!
//! Kept as `crate::agent_render` so the shell's callers and tests keep their
//! paths; the implementation and its tests live in `bae_headless::frames`.

pub use bae_headless::frames::GpuFrames;
