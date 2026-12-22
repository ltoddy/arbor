use crate::repository::RepositoryError;

#[derive(Default)]
pub enum PatchStatus {
    #[default]
    Empty,
    Loading,
    Ready,
    Unavailable,
    Error(String),
}

impl PatchStatus {
    pub fn error(error: RepositoryError) -> Self {
        Self::Error(error.to_string())
    }
}
