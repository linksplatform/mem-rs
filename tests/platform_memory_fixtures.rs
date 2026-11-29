//! Interoperability with files written by C# Platform.Memory 0.4.1.

use {
    platform_mem::{FileMapped, RawMem, Result},
    std::{fs, sync::Mutex},
};

const EMPTY: &[u8] = include_bytes!("fixtures/platform-memory/empty.bin");
const ALIGNED: &[u8] = include_bytes!("fixtures/platform-memory/u64-aligned.bin");
const PARTIAL: &[u8] = include_bytes!("fixtures/platform-memory/u64-partial.bin");

struct WarningLog(Mutex<Vec<String>>);

static WARNINGS: WarningLog = WarningLog(Mutex::new(Vec::new()));

impl log::Log for WarningLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Warn && metadata.target() == "platform_mem::file_mapped"
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            self.0.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

#[test]
fn opens_csharp_files_and_warns_about_partial_elements() -> Result<()> {
    log::set_logger(&WARNINGS).unwrap();
    log::set_max_level(log::LevelFilter::Warn);

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("fixture.bin");

    fs::write(&path, EMPTY)?;
    // This element size does not divide the 4096 bytes added when opening.
    // Fresh padding must not count toward the stored length or the warning.
    assert!(FileMapped::<[u8; 3]>::open(&path)?.is_empty());

    fs::write(&path, ALIGNED)?;
    // The fixture is little-endian and FileMapped reads native-endian values.
    assert_eq!(FileMapped::<u64>::open(&path)?.allocated(), [1_u64, 2, 0].map(u64::to_le));
    assert!(WARNINGS.0.lock().unwrap().is_empty());

    let complete = [1_u64, 2, 3].map(u64::to_le);
    fs::write(&path, PARTIAL)?;
    assert_eq!(FileMapped::<u64>::open(&path)?.allocated(), complete);
    assert_eq!(WARNINGS.0.lock().unwrap().len(), 1);

    fs::write(&path, PARTIAL)?;
    let mut mem = FileMapped::<u64>::from_path(&path)?;
    assert_eq!(mem.adopt_stored()?, complete);
    mem.close()?;

    let bytes = fs::read(&path)?;
    assert_eq!(bytes.len() as u64, FileMapped::<u64>::MIN_FILE_SIZE);
    assert_eq!(&bytes[..PARTIAL.len()], PARTIAL);
    assert!(bytes[PARTIAL.len()..].iter().all(|&byte| byte == 0));

    let warnings = std::mem::take(&mut *WARNINGS.0.lock().unwrap());
    assert_eq!(warnings.len(), 2);
    for warning in warnings {
        assert!(warning.starts_with("ignoring 2 trailing bytes of an incomplete 8-byte element"));
    }
    Ok(())
}
