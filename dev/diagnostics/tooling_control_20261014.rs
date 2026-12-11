// GPL-3.0-only. Unrun actual std control; no alternate resolution.
use std::{fs, io, path::PathBuf};
fn main() -> io::Result<()> {
    let path = PathBuf::from(std::env::args_os().nth(1).expect("fresh absolute path"));
    assert!(path.is_absolute());
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    std::io::Write::write_all(&mut file, b"Independent actual std canonicalization control\r\n")?;
    drop(file);
    println!("cwd={:?} input={:?} metadata_bytes={}", std::env::current_dir()?,path,fs::metadata(&path)?.len());
    match fs::canonicalize(&path) {
        Ok(resolved) => println!("canonicalize_passed=true resolved={resolved:?}"),
        Err(error) => {
            println!("canonicalize_passed=false kind={:?} raw_os_code={:?}",error.kind(),error.raw_os_error());
            std::process::exit(1);
        }
    }
    Ok(())
}
