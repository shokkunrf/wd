// These tests run the built binary and real git as child processes, so they bypass the wrappers.
#![allow(clippy::disallowed_methods)]
// Needs the seams of a build with debug assertions: WD_TEST_WORKSPACES, WD_TEST_TOKEN_SOCKET.
#![cfg(debug_assertions)]

mod container;
mod delete;
mod new;
mod open;
