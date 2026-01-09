use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    /// Something the person can fix: empty text, a bad key, a wrong file type.
    #[error("{0}")]
    Input(String),
    #[error("Font problem: {0}")]
    Font(String),
    #[error("This font's licence doesn't allow embedding, so it can't be used as a template.")]
    FontRestricted,
    #[error("Couldn't read the PDF: {0}")]
    Pdf(String),
    #[error("Couldn't read the Word document: {0}")]
    Docx(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
