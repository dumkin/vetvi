//! Stand-in for an installed two-file comparison tool. No UI or network.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{env, fs, path::PathBuf};

fn main() {
    let args = env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let [before, after] = args.as_slice() else {
        panic!("Expected exactly two paths.");
    };
    let dir = env::current_dir().unwrap().canonicalize().unwrap();
    for path in [before, after] {
        assert_eq!(path.parent().unwrap().canonicalize().unwrap(), dir);
        assert!(path.metadata().unwrap().permissions().readonly());
    }
    assert_eq!(before.file_name().unwrap(), "before.bin");
    assert_eq!(after.file_name().unwrap(), "after.bin");
    assert_eq!(fs::read(before).unwrap(), [0, 2, 255]);
    assert_eq!(fs::read(after).unwrap(), [0, 3, 255]);
    fs::write(dir.join("checked"), []).unwrap();
}
