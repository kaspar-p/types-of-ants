use std::{path::PathBuf, sync::Arc};

use ant_library_test::axum_test_client::TestClient;
use ant_printing_press::{
    make_routes,
    roll::{ReceiptFile, Roll},
    state::AntPrintingPressState,
};
use tempfile::TempDir;

pub struct Fixture {
    pub client: TestClient,
    receipts: PathBuf,
    _dir: TempDir,
}

impl Fixture {
    /// The printer, with paper in it.
    pub async fn new() -> Self {
        Self::with(|path| ReceiptFile::new(path)).await
    }

    /// The printer, out of paper.
    pub async fn out_of_paper() -> Self {
        Self::with(|path| ReceiptFile::out_of_paper(path)).await
    }

    async fn with(roll: impl FnOnce(PathBuf) -> ReceiptFile) -> Self {
        let dir = TempDir::new().unwrap();
        let receipts = dir.path().join("receipts");
        let roll: Arc<dyn Roll> = Arc::new(roll(receipts.clone()));
        let api = make_routes(&AntPrintingPressState { roll }).unwrap();
        Self {
            client: TestClient::new(api).await,
            receipts,
            _dir: dir,
        }
    }

    /// Everything printed so far, its text and the printer's commands between.
    pub fn printed(&self) -> String {
        match std::fs::read(&self.receipts) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => panic!(
                "read {}: {}",
                self.receipts.display(),
                ant_library::errors::chain(&e)
            ),
        }
    }
}
