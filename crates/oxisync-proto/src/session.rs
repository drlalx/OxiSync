//! Sans-I/O BEP session state machine enforcing valid protocol transitions.

use crate::{BepMessage, Hello, ProtoError};

/// Lifecycle state of a single BEP peer connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    /// Waiting for the remote peer's pre-auth `Hello` message.
    AwaitHello,
    /// `Hello` received; waiting for the initial `ClusterConfig`.
    AwaitClusterConfig {
        /// Peer handshake metadata.
        peer_hello: Hello,
    },
    /// Handshake complete; indexes, requests, responses, progress, and pings are permitted.
    Active {
        /// Peer handshake metadata.
        peer_hello: Hello,
        /// Whether the peer announced a secondary multi-connection channel.
        secondary: bool,
    },
    /// Connection closed (no further protocol messages permitted).
    Closed {
        /// Reason reported by `Close`, if any.
        reason: Option<String>,
    },
}

/// Sans-I/O BEP connection state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BepSession {
    state: SessionState,
}

impl Default for BepSession {
    fn default() -> Self {
        Self::new()
    }
}

impl BepSession {
    /// Creates a new session in [`SessionState::AwaitHello`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: SessionState::AwaitHello,
        }
    }

    /// Returns the current lifecycle state.
    #[must_use]
    pub const fn state(&self) -> &SessionState {
        &self.state
    }

    /// Advances from `AwaitHello` to `AwaitClusterConfig`.
    ///
    /// # Errors
    /// Returns [`ProtoError::UnexpectedState`] if `Hello` was not expected.
    pub fn on_hello(&mut self, hello: Hello) -> Result<(), ProtoError> {
        match &self.state {
            SessionState::AwaitHello => {
                self.state = SessionState::AwaitClusterConfig { peer_hello: hello };
                Ok(())
            }
            _ => Err(ProtoError::UnexpectedState(
                "received Hello outside AwaitHello state",
            )),
        }
    }

    /// Validates and applies an incoming post-authentication BEP message.
    ///
    /// # Errors
    /// Returns [`ProtoError::UnexpectedState`] if `msg` is illegal in the current state.
    pub fn on_message(&mut self, msg: &BepMessage) -> Result<(), ProtoError> {
        match (&self.state, msg) {
            (SessionState::AwaitHello, _) => Err(ProtoError::UnexpectedState(
                "received BEP message before Hello",
            )),
            (SessionState::Closed { .. }, _) => Err(ProtoError::UnexpectedState(
                "received BEP message after Close",
            )),
            (SessionState::AwaitClusterConfig { .. }, BepMessage::Close(close)) => {
                self.state = SessionState::Closed {
                    reason: Some(close.reason.clone()),
                };
                Ok(())
            }
            (SessionState::AwaitClusterConfig { peer_hello }, BepMessage::ClusterConfig(cc)) => {
                self.state = SessionState::Active {
                    peer_hello: peer_hello.clone(),
                    secondary: cc.secondary,
                };
                Ok(())
            }
            (SessionState::AwaitClusterConfig { .. }, _) => Err(ProtoError::UnexpectedState(
                "expected ClusterConfig before data messages",
            )),
            (SessionState::Active { .. }, BepMessage::Close(close)) => {
                self.state = SessionState::Closed {
                    reason: Some(close.reason.clone()),
                };
                Ok(())
            }
            (SessionState::Active { .. }, _) => Ok(()),
        }
    }
}
