//! Shares the library of the application with other devices, and reads theirs.
//!
//! Over iroh: QUIC connections, encrypted, between devices known by their
//! public key ([`EndpointId`]), found through its address lookup. A server lets
//! in only the clients that its user accepted once. The protocol is in
//! [`protocol`]. Files are read through [`engine::RemoteFile`], which FFmpeg
//! reads as it reads a file.

mod client;
mod node;
pub mod protocol;
mod server;

pub use client::{ClientError, Connecting, Peer, Pending};
pub use iroh::{EndpointId, SecretKey};
pub use node::{Node, StartError};
pub use protocol::{
    Chosen, Entry, Found, InvalidName, Kept, Kind, Progress, Refusal, RelPath, Remembered, Root,
    RootId,
};
pub use server::{Catalog, Decision, Library, Listed, ServerEvent};

#[cfg(test)]
mod tests;
