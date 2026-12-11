//! One bounded installation-associated playlist deletion receipt, owned by Application.
use super::CollectionControl;
use crate::{collections::playlists::DeleteReceipt, storage::AppPaths};
use std::{
    fs,
    io::{self, Read, Write},
};
const LIMIT: usize = 128 * 1024;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u8,
    root: Vec<u16>,
    receipt: i64,
}
#[derive(Default)]
pub(super) struct State {
    expected: Option<Vec<u8>>,
}
fn root(paths: &AppPaths) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    paths.root().as_os_str().encode_wide().collect()
}
fn read(paths: &AppPaths) -> io::Result<Option<Vec<u8>>> {
    let path = paths.data_dir().join("playlist-deletion.json");
    paths.validate_data_path(&path)?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(io::Error::other(
            "Playlist deletion record exceeds its bound.",
        ));
    }
    Ok(Some(bytes))
}
fn decode(paths: &AppPaths, bytes: &[u8]) -> io::Result<DeleteReceipt> {
    let record: Record = serde_json::from_slice(bytes).map_err(io::Error::other)?;
    if record.schema != 1 || record.root.len() > 16384 || record.root != root(paths) {
        return Err(io::Error::other(
            "Playlist deletion record belongs to another installation or version.",
        ));
    }
    DeleteReceipt::new(record.receipt).map_err(io::Error::other)
}
impl State {
    pub(super) fn execute(
        &mut self,
        paths: &AppPaths,
        control: CollectionControl,
    ) -> io::Result<Option<DeleteReceipt>> {
        let path = paths.data_dir().join("playlist-deletion.json");
        paths.validate_data_path(&path)?;
        match control {
            CollectionControl::ReadDeleteRecord => {
                let bytes = read(paths)?;
                let receipt = bytes.as_ref().map(|b| decode(paths, b)).transpose()?;
                self.expected = bytes;
                Ok(receipt)
            }
            CollectionControl::WriteDeleteRecord(receipt) => {
                let root = root(paths);
                if root.len() > 16384 {
                    return Err(io::Error::other("Installation root exceeds receipt bound."));
                }
                let bytes = serde_json::to_vec(&Record {
                    schema: 1,
                    root,
                    receipt: receipt.get(),
                })
                .map_err(io::Error::other)?;
                if bytes.len() > LIMIT {
                    return Err(io::Error::other(
                        "Playlist deletion record exceeds its bound.",
                    ));
                }
                let mut file = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&path)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                self.expected = Some(bytes);
                Ok(Some(receipt))
            }
            CollectionControl::ClearDeleteRecord(receipt) => {
                let expected = self.expected.as_ref().ok_or_else(|| {
                    io::Error::other(
                        "Read the original playlist deletion record before clearing it.",
                    )
                })?;
                if decode(paths, expected)? != receipt || read(paths)?.as_ref() != Some(expected) {
                    return Err(io::Error::other(
                        "Playlist deletion record changed; existing bytes preserved.",
                    ));
                }
                fs::remove_file(&path)?;
                self.expected = None;
                Ok(None)
            }
        }
    }
}
