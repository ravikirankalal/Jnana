//! What the system said went wrong with a file, in words for a sentence a
//! person reads. The system's own text goes to the log.
//!
//! Not here: a server's errors (shown as the server says them), why a
//! connection failed (`jnana_db`).

use std::io::ErrorKind;

/// `e` in words, lower case, without the system's error number.
pub fn io_words(e: &std::io::Error) -> String {
    log::warn!("file error: {e}");
    let words = match e.kind() {
        ErrorKind::PermissionDenied => "permission denied",
        ErrorKind::NotFound => "the file or folder isn’t there",
        ErrorKind::NotADirectory => "part of the path is a file, not a folder",
        ErrorKind::IsADirectory => "that name is a folder",
        ErrorKind::AlreadyExists => "something with that name is already there",
        ErrorKind::DirectoryNotEmpty => "the folder isn’t empty",
        ErrorKind::StorageFull => "the disk is full",
        ErrorKind::ReadOnlyFilesystem => "the disk is read-only",
        ErrorKind::InvalidFilename => "the name can’t be used",
        _ => {
            let said = e.to_string();
            return said.split(" (os error ").next().unwrap_or_default().to_string();
        }
    };
    words.to_string()
}

/// [`io_words`] through an error with its context ("reading x: …"): each
/// file error in the chain is said in words.
pub fn error_words(e: &anyhow::Error) -> String {
    let said: Vec<String> = e.chain().map(|cause| cause.downcast_ref::<std::io::Error>().map_or_else(|| cause.to_string(), io_words)).collect();
    said.join(": ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_error_is_said_without_its_number() {
        assert_eq!(io_words(&std::io::Error::from(ErrorKind::NotADirectory)), "part of the path is a file, not a folder");
        let other = io_words(&std::io::Error::from_raw_os_error(5));
        assert!(!other.contains("os error"), "{other}");
    }
}
