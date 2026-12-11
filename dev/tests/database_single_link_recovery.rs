//! Complete-set refusal precedes the first scratch unlink, including Drop.
use super::*;
use crate::test_support::Sandbox;

#[test]
fn scratch_alias_refusal_preserves_all_entries_before_prepare_and_cleanup() {
    for cleanup in [false, true] {
        let sandbox = Sandbox::new("database-link-scratch");
        let paths = sandbox.paths.recovery_paths();
        let scratch = Scratch::prepare(&paths).unwrap();
        for suffix in ["", "-journal"] {
            fs::write(artifact(&paths, suffix), suffix.as_bytes()).unwrap();
        }
        let alias = sandbox.paths.root().join("scratch-journal-alias");
        fs::hard_link(artifact(&paths, "-journal"), &alias).unwrap();
        if cleanup {
            assert!(scratch.cleanup().is_err());
        } else {
            // Retain the original owner while prepare rejects the complete set.
            assert!(Scratch::prepare(&paths).is_err());
            drop(scratch);
        }
        assert!(artifact(&paths, "").exists());
        assert_eq!(fs::read(artifact(&paths, "-journal")).unwrap(), b"-journal");
        assert_eq!(fs::read(alias).unwrap(), b"-journal");
    }
}
