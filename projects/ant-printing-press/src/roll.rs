//! Where receipts print: the USB printer, or a file on a machine without one.

use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Context;
use escpos::{
    driver::{Driver, UsbDriver},
    errors::{PrinterError, Result},
};

/// Where receipts print.
pub trait Roll: Send + Sync {
    /// The printer, open for one receipt.
    fn open(&self) -> std::result::Result<Opened, anyhow::Error>;
}

/// An open printer, as escpos drives it.
#[derive(Clone)]
pub struct Opened(Arc<dyn Driver + Send + Sync>);

impl Driver for Opened {
    fn name(&self) -> String {
        self.0.name()
    }

    fn write(&self, data: &[u8]) -> Result<()> {
        self.0.write(data)
    }

    fn read(&self, buf: &mut [u8]) -> Result<usize> {
        self.0.read(buf)
    }

    fn flush(&self) -> Result<()> {
        self.0.flush()
    }
}

/// The receipt printer on antworker005's USB.
pub struct UsbPrinter;

impl Roll for UsbPrinter {
    fn open(&self) -> std::result::Result<Opened, anyhow::Error> {
        const VENDOR_ID: u16 = 0x0483;
        const PRODUCT_ID: u16 = 0x070b;
        let driver = UsbDriver::open(VENDOR_ID, PRODUCT_ID, None, None).context("driver init")?;
        Ok(Opened(Arc::new(driver)))
    }
}

/// Receipts appended to a file as the text they'd print, for dev and tests, which have no
/// printer. It answers status requests the way an online printer does.
pub struct ReceiptFile {
    path: PathBuf,
    paper: bool,
}

impl ReceiptFile {
    /// A printer with paper.
    pub fn new(path: PathBuf) -> Self {
        Self { path, paper: true }
    }

    /// A printer whose paper ran out.
    pub fn out_of_paper(path: PathBuf) -> Self {
        Self { path, paper: false }
    }
}

impl Roll for ReceiptFile {
    fn open(&self) -> std::result::Result<Opened, anyhow::Error> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("open {}", self.path.display()))?;
        Ok(Opened(Arc::new(FileDriver {
            file: Mutex::new(file),
            paper: self.paper,
        })))
    }
}

/// The status bytes ESC/POS printers answer with, 0xx1xx10b: online, and the roll paper sensor
/// with paper or at its end.
const STATUS_ONLINE: u8 = 0b0001_0010;
const STATUS_PAPER_PRESENT: u8 = 0b0001_0010;
const STATUS_PAPER_END: u8 = 0b0111_0010;

struct FileDriver {
    file: Mutex<File>,
    paper: bool,
}

impl Driver for FileDriver {
    fn name(&self) -> String {
        "receipt file".to_string()
    }

    fn write(&self, data: &[u8]) -> Result<()> {
        let mut file = self
            .file
            .lock()
            .map_err(|e| PrinterError::Io(ant_library::errors::chain(&e)))?;
        file.write_all(&paper_text(data))
            .map_err(|e| PrinterError::Io(ant_library::errors::chain(&e)))
    }

    /// The answers to the printer's and the roll paper sensor's status requests, in that order.
    fn read(&self, buf: &mut [u8]) -> Result<usize> {
        let paper = if self.paper {
            STATUS_PAPER_PRESENT
        } else {
            STATUS_PAPER_END
        };
        let status = [STATUS_ONLINE, paper];
        let n = status.len().min(buf.len());
        buf[..n].copy_from_slice(&status[..n]);
        Ok(n)
    }

    fn flush(&self) -> Result<()> {
        Ok(())
    }
}

const ESC: u8 = 0x1b;
const GS: u8 = 0x1d;
const DLE: u8 = 0x10;

/// The text `commands` put on paper: each line feed a newline, without the commands that style,
/// cut, or ask for status. The commands ant-printing-press sends, never one split over two
/// writes.
fn paper_text(commands: &[u8]) -> Vec<u8> {
    let mut text = vec![];
    let mut i = 0;
    while i < commands.len() {
        match commands[i..] {
            // Feed n lines.
            [ESC, b'd', n, ..] => {
                text.extend(std::iter::repeat_n(b'\n', n.into()));
                i += 3;
            }
            // Initialize.
            [ESC, b'@', ..] => i += 2,
            // Bold and justify.
            [ESC, b'E' | b'a', _, ..] => i += 3,
            // Real-time status.
            [DLE, 0x04, _, _, ..] => i += 4,
            // Feed n and cut.
            [GS, b'V', b'A', _, ..] => {
                text.push(b'\n');
                i += 4;
            }
            [byte, ..] => {
                text.push(byte);
                i += 1;
            }
            [] => break,
        }
    }
    text
}
