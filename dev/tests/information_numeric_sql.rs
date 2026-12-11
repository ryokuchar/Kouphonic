//! Real SQL summary fixture; no media files or live application owners.
use super::*;
use crate::{
    settings::{MetadataSettings, Settings},
    test_support::Sandbox,
};

impl Database {
    pub(crate) fn with_information_numeric_case(
        role: usize,
        text: &str,
        total: Option<u32>,
        check: impl FnOnce(&Information, &crate::library_fields::FieldRegistry),
    ) {
        let sandbox = Sandbox::new("information-numeric-prefix");
        let mut settings = Settings::default();
        let mut registry = settings.metadata.registry().unwrap();
        registry.materialize_information_roles();
        let roles = &mut registry.roles.information.as_mut().unwrap().fields;
        *roles = [None; 8];
        roles[role] = Some(FieldId::COMPOSER);
        if total.is_some() {
            roles[role + 1] = Some(FieldId::ALBUM_ARTIST);
        }
        settings.metadata = MetadataSettings::from_registry(registry.clone()).unwrap();
        crate::settings::save_settings(&sandbox.paths, &settings).unwrap();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        super::super::tests::seed(&db, 1).unwrap();
        db.c()
            .execute("UPDATE tracks SET file_bytes=1,modified_ns=1", [])
            .unwrap();
        db.install_field_registry(&settings).unwrap();
        db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(1,1,1,2)", []).unwrap();
        db.c().execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(1,0,'composer',0,?1,0,'COMPOSER',x'')", [text]).unwrap();
        if let Some(total) = total {
            db.c().execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(1,1,'album_artist',0,?1,0,'ALBUMARTIST',x'')", [total.to_string()]).unwrap();
        }
        let info = db
            .information(
                TrackId::new(1).unwrap(),
                Budget::default().reserve().unwrap(),
            )
            .unwrap();
        check(&info, &registry);
        let stored: String = db
            .c()
            .query_row(
                "SELECT text FROM selected_values WHERE field='composer'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            stored, text,
            "Presentation must preserve the full SQL value"
        );
        db.close().unwrap();
    }
}
