use crate::ServiceStatus;

/// Structured domain errors that the UI layer can map to user-friendly messages.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DomainError {
    #[error("invalid service state transition from {from:?} to {to:?}")]
    InvalidStateTransition {
        from: ServiceStatus,
        to: ServiceStatus,
    },
    #[error("invalid port number: {0}")]
    InvalidPort(u16),
    #[error("invalid setting key: {0:?}")]
    InvalidSettingKey(String),
}
