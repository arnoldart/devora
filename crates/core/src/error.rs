use devora_database::DatabaseError;
use devora_platform::PlatformError;
use devora_runtime_manager::RuntimeError;
use devora_service_manager::ServiceError;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Platform(#[from] PlatformError),
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error(transparent)]
    Service(#[from] ServiceError),
    #[error(transparent)]
    Runtime(#[from] RuntimeError),
    #[error("{0}")]
    Message(String),
}
