//! Writes or reads the shared native-endian u64 fixtures used by Memory #101.

use platform_mem::{FileMapped, RawMem, Resizable, capacity};
use std::{env, fs, path::Path};

fn values(count: usize) -> impl Iterator<Item = u64> {
    (0..count).map(move |i| if i == count - 1 { 0 } else { 0x0102_0304_0506_0708 + i as u64 })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() != 2 || (args[0] != "write" && args[0] != "read") {
        return Err("Expected write|read DIRECTORY".into());
    }

    let page = capacity::page_size();
    for count in [0, 3, page / 8, page / 8 + 1] {
        let path = Path::new(&args[1]).join(format!("{count}.bin"));
        let length = (count * 8) as u64;
        let reservation = capacity::round_up(count * 8, page).unwrap().max(page);
        if args[0] == "write" {
            let mut mem = FileMapped::<u64>::from_path(&path)?;
            mem.set_capacity((reservation + page) / 8)?;
            mem.grow_from_slice(&values(count).collect::<Vec<_>>())?;
            assert_eq!(fs::metadata(&path)?.len(), (reservation + page) as u64, "{path:?}");
            if count == 3 {
                mem.close()?;
            }
        } else {
            assert_eq!(fs::metadata(&path)?.len(), length, "{path:?}");
            let mem = FileMapped::<u64>::open(&path)?;
            assert_eq!(fs::metadata(&path)?.len(), reservation as u64, "{path:?}");
            assert_eq!(mem.len(), count, "{path:?}");
            assert!(mem.iter().copied().eq(values(count)), "unexpected values in {path:?}");
            mem.close()?;
        }
        assert_eq!(fs::metadata(&path)?.len(), length, "{path:?}");
    }
    Ok(())
}
