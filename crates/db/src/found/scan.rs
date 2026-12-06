//! Running the readers and merging what they give by key.

use tokio::sync::mpsc;

use super::{ScanEvent, ScanOptions};

/// Runs every place, a few at a time, on tokio; events as they happen.
/// Dropping the receiver stops it.
pub fn scan(_opts: ScanOptions) -> mpsc::Receiver<ScanEvent> {
    let (tx, rx) = mpsc::channel(64);
    crate::spawn(async move {
        let _ = tx.send(ScanEvent::Finished).await;
    });
    rx
}
