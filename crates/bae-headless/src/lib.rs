//! Headless (no-window) host services for BAE.
//!
//! This crate holds the parts the command line, agents and the desktop app
//! share without depending on the user interface: frames rendered for agents
//! here, and (in later steps) the project session and the rest of the
//! windowless host. It has no `egui`, `winit`, `bae-ui` or `bae-ui-motion`
//! dependency; the interface crates depend on it and inject their own
//! resources (the window's GPU, actions, dialogs).

pub mod frames;
