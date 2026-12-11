//! Generated-only admission controls; no music/user database is modified.
use super::*;
use crate::test_support::Sandbox;

#[test]
fn database_link_boundary_rejects_every_original_member_before_scratch_cleanup() {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let sandbox = Sandbox::new("database-link-original-set");
        Database::open(sandbox.paths.clone())
            .unwrap()
            .close()
            .unwrap();
        let main = sandbox.paths.database_path();
        let member = std::path::PathBuf::from(format!("{}{suffix}", main.display()));
        if !suffix.is_empty() {
            std::fs::write(&member, b"generated companion").unwrap();
        }
        let alias = sandbox.paths.root().join("preserved-alias.db");
        std::fs::hard_link(&member, &alias).unwrap();
        let scratch = sandbox.paths.recovery_paths();
        std::fs::create_dir(scratch.database_path().parent().unwrap()).unwrap();
        std::fs::write(scratch.database_path(), b"preserved scratch image").unwrap();
        let paths = [
            main.to_path_buf(),
            member,
            alias,
            scratch.database_path().to_path_buf(),
        ];
        let bytes = paths
            .iter()
            .map(std::fs::read)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let error = Database::open(sandbox.paths.clone())
            .err()
            .expect("linked set must fail");
        assert!(
            error.to_string().contains("exactly one hard link"),
            "{error}"
        );
        for (path, before) in paths.iter().zip(bytes) {
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
    }
}

#[test]
fn database_link_boundary_zero_length_alias_is_not_initialized() {
    let sandbox = Sandbox::new("database-link-empty");
    let main = sandbox.paths.database_path();
    std::fs::write(main, []).unwrap();
    let alias = sandbox.paths.root().join("preserved-empty-alias.db");
    std::fs::hard_link(main, &alias).unwrap();
    assert!(Database::open(sandbox.paths.clone()).is_err());
    assert_eq!(std::fs::metadata(main).unwrap().len(), 0);
    assert_eq!(std::fs::metadata(alias).unwrap().len(), 0);
}

#[test]
fn database_link_boundary_allows_normal_creation_reopen_and_music_identity_aliases() {
    let sandbox = Sandbox::new("database-link-normal");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    tests::seed(&db, 2).unwrap();
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(db.revision().unwrap(), 1);
    db.close().unwrap();
    let music = sandbox.paths.root().join("generated-music.wav");
    std::fs::write(&music, b"generated identity bytes").unwrap();
    let alias = sandbox.paths.root().join("generated-music-alias.wav");
    std::fs::hard_link(&music, &alias).unwrap();
    let a = crate::import_source::identify(&music).unwrap();
    let b = crate::import_source::identify(&alias).unwrap();
    assert_eq!(a.path_key, b.path_key);
    drop(crate::import_source::open_verified(&a).unwrap());
}
