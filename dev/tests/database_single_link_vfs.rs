//! Exercise actual native handles and veto deletion/SHM before delegation.
use super::*;
use crate::{database::Database, test_support::Sandbox};
use rusqlite::{Connection, OpenFlags};

fn path_name(path: &Path) -> CString {
    CString::new(path.to_str().unwrap()).unwrap()
}

struct Mapping(*mut ffi::sqlite3_file);
impl Drop for Mapping {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // Direct native mappings are outside SQLite's pager bookkeeping.
            // Release on fixture failure before the connection/sandbox drops.
            unsafe { shm_unmap(self.0, 0) };
        }
    }
}
#[test]
fn vfs_link_boundary_rejects_open_without_exposing_native_or_losing_aliases() {
    // This reaches the pre-open group veto; it does not exercise rejection
    // after native xOpen succeeds.
    let sandbox = Sandbox::new("database-link-native-open");
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    let alias = sandbox.paths.root().join("native-main-alias.db");
    std::fs::hard_link(sandbox.paths.database_path(), &alias).unwrap();
    let vfs = LocalVfs::register(sandbox.paths.clone()).unwrap();
    assert!(
        Connection::open_with_flags_and_vfs(
            sandbox.paths.database_path(),
            OpenFlags::SQLITE_OPEN_READ_WRITE,
            vfs.name()
        )
        .is_err()
    );
    assert_eq!(vfs.metrics().open_files.load(Ordering::Acquire), 0);
    assert_eq!(vfs.metrics().factory_names.load(Ordering::Acquire), 0);
    assert_eq!(
        std::fs::read(sandbox.paths.database_path()).unwrap(),
        before
    );
    assert_eq!(std::fs::read(alias).unwrap(), before);
}

#[test]
fn vfs_link_boundary_vetoes_whole_set_delete_shm_map_and_shm_unlink_but_closes() {
    let sandbox = Sandbox::new("database-link-native-side");
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let mut vfs = LocalVfs::register(sandbox.paths.clone()).unwrap();
    vfs.admit();
    let connection = Connection::open_with_flags_and_vfs(
        sandbox.paths.database_path(),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
        vfs.name(),
    )
    .unwrap();
    let mut pointer: *mut ffi::sqlite3_file = ptr::null_mut();
    assert_eq!(
        unsafe {
            ffi::sqlite3_file_control(
                connection.handle(),
                c"main".as_ptr(),
                ffi::SQLITE_FCNTL_FILE_POINTER,
                (&mut pointer as *mut *mut ffi::sqlite3_file).cast(),
            )
        },
        ffi::SQLITE_OK
    );
    assert!(!pointer.is_null());
    let shm = sandbox.paths.data_dir().join("library.db-shm");
    let journal = sandbox.paths.data_dir().join("library.db-journal");
    let mut initial_mapping = ptr::null_mut();
    let mut mapping = Mapping(pointer);
    assert_eq!(
        unsafe { shm_map(pointer, 0, 32768, 1, &mut initial_mapping) },
        ffi::SQLITE_OK
    );
    assert!(!initial_mapping.is_null());
    let shm_before = std::fs::read(&shm).unwrap();
    std::fs::write(&journal, b"preserved journal name").unwrap();
    let alias = sandbox.paths.root().join("native-shm-alias");
    std::fs::hard_link(&shm, &alias).unwrap();
    let name = path_name(&journal);
    assert_eq!(
        unsafe { delete(&mut *vfs.vfs, name.as_ptr(), 0) },
        ffi::SQLITE_IOERR_DELETE
    );
    let mut mapped = ptr::null_mut();
    assert_eq!(
        unsafe { shm_map(pointer, 1, 32768, 1, &mut mapped) },
        ffi::SQLITE_IOERR_SHMMAP
    );
    assert!(mapped.is_null());
    let unmap_code = unsafe { shm_unmap(pointer, 1) };
    mapping.0 = ptr::null_mut();
    assert_eq!(unmap_code, ffi::SQLITE_IOERR_DELETE);
    assert_eq!(std::fs::read(&journal).unwrap(), b"preserved journal name");
    assert_eq!(std::fs::read(&shm).unwrap(), shm_before);
    assert_eq!(std::fs::read(&alias).unwrap(), shm_before);
    // Native unmap(delete=0) must have released its mapped-file handle. A
    // fresh deny-share handle can coexist only after that release.
    use std::os::windows::fs::OpenOptionsExt;
    let released = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&shm)
        .unwrap();
    drop(released);
    connection.close().unwrap();
    assert_eq!(vfs.metrics().open_files.load(Ordering::Acquire), 0);
    assert_eq!(vfs.metrics().factory_names.load(Ordering::Acquire), 0);
}

#[test]
fn native_handle_check_observes_late_alias_and_keeps_the_borrowed_handle_alive() {
    let sandbox = Sandbox::new("database-link-late-native");
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let vfs = LocalVfs::register(sandbox.paths.clone()).unwrap();
    let connection = Connection::open_with_flags_and_vfs(
        sandbox.paths.database_path(),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
        vfs.name(),
    )
    .unwrap();
    let mut pointer: *mut ffi::sqlite3_file = ptr::null_mut();
    assert_eq!(
        unsafe {
            ffi::sqlite3_file_control(
                connection.handle(),
                c"main".as_ptr(),
                ffi::SQLITE_FCNTL_FILE_POINTER,
                (&mut pointer as *mut *mut ffi::sqlite3_file).cast(),
            )
        },
        ffi::SQLITE_OK
    );
    let native = unsafe { file(pointer).native };
    assert!(unsafe { crate::platform::validate_sqlite_native(native) }.is_ok());
    let alias = sandbox.paths.root().join("late-native-alias.db");
    std::fs::hard_link(sandbox.paths.database_path(), &alias).unwrap();
    assert!(unsafe { crate::platform::validate_sqlite_native(native) }.is_err());
    let mut native_size = -1;
    assert_eq!(
        unsafe { ((*(*native).pMethods).xFileSize.unwrap())(native, &mut native_size) },
        ffi::SQLITE_OK
    );
    assert_eq!(
        native_size,
        std::fs::metadata(sandbox.paths.database_path())
            .unwrap()
            .len() as i64
    );
    connection.close().unwrap();
    assert_eq!(vfs.metrics().open_files.load(Ordering::Acquire), 0);
}
