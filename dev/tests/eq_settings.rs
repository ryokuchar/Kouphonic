use super::*;
use crate::{
    ownership::InstallationGuard,
    settings::{self, Settings},
    test_support::Sandbox,
};

fn action(doc: &EqDocument, action: ProfileAction) -> EqDocument {
    doc.apply_action(&action).unwrap()
}
fn rename(doc: &EqDocument, id: ProfileId, name: &str) -> EqDocument {
    action(
        doc,
        ProfileAction::Rename {
            profile: id,
            name: ProfileName::new(name).unwrap(),
        },
    )
}
#[cfg(windows)]
#[test]
fn eq_settings_repeated_full_profile_edits_and_switches_preserve_other_profiles() {
    let mut doc = EqDocument::default();
    for index in 0..MAX_PROFILES {
        if index != 0 {
            doc = action(&doc, ProfileAction::New);
        }
        let profile = doc.active_profile_id;
        for _ in 0..MAX_POINTS {
            doc = action(&doc, ProfileAction::AddPoint { profile });
        }
    }
    let ids: Vec<_> = doc.profiles.as_slice().iter().map(|p| p.id).collect();
    let counters = (doc.next_profile_id, doc.next_point_id);
    let mut calls = 0;
    let mut bytes = 0;
    for turn in 0..128 {
        let profile = ids[turn % MAX_PROFILES];
        let before = doc.clone();
        let point = before.profiles.as_slice()[turn % MAX_PROFILES]
            .points
            .as_slice()[0]
            .id;
        for edit in [
            ProfileAction::Select { profile },
            ProfileAction::SetPreamp {
                profile,
                branch: PreampBranch::Applied,
                value: PreampDb::new(if turn % 2 == 0 { -3.123456789 } else { 4.5 }).unwrap(),
            },
            ProfileAction::SetPoint {
                profile,
                point,
                field: PointField::Gain,
                value: turn as f64 / 128.0,
            },
            ProfileAction::Select { profile },
        ] {
            let old = doc.clone();
            let (next, allocated, requested) =
                crate::performance_support::allocations(|| doc.apply_action(&edit).unwrap());
            calls += allocated;
            bytes += requested;
            next.validate_successor(&old).unwrap();
            assert_eq!(
                next.revision.get(),
                old.revision.get() + u64::from(next != old)
            );
            doc = next;
        }
        assert_eq!(doc.active_profile_id, profile);
        assert_eq!((doc.next_profile_id, doc.next_point_id), counters);
        for (old, new) in before
            .profiles
            .as_slice()
            .iter()
            .zip(doc.profiles.as_slice())
        {
            assert_eq!(
                old.points
                    .as_slice()
                    .iter()
                    .map(|p| p.id)
                    .collect::<Vec<_>>(),
                new.points
                    .as_slice()
                    .iter()
                    .map(|p| p.id)
                    .collect::<Vec<_>>()
            );
            if old.id != profile {
                assert_eq!(old, new);
            }
        }
    }
    println!(
        "EQ_PROFILE_ALLOCATION_OBSERVATION operations=512 allocations={calls} requested_bytes={bytes}"
    );
}
#[test]
fn eq_settings_equal_signed_zero_edits_preserve_bits_bytes_and_revisions() {
    for (original, edited) in [(0.0_f64, -0.0_f64), (-0.0_f64, 0.0_f64)] {
        for field in 0..3 {
            let mut doc = EqDocument::default();
            let profile = doc.active_profile_id;
            doc = action(&doc, ProfileAction::AddPoint { profile });
            // Seed the exact saved representation; an explicit equal edit must
            // preserve either sign, including at exhausted revision counters.
            let mut profiles = doc.profiles.into_vec();
            profiles[0].preamp_applied_db = PreampDb::new(original).unwrap();
            profiles[0].preamp_without_db = PreampDb::new(original).unwrap();
            profiles[0].revision = ProfileRevision::new(u64::MAX).unwrap();
            let mut points = profiles[0].points.clone().into_vec();
            let point = points[0].id;
            points[0].gain_db = PointGainDb::new(original).unwrap();
            profiles[0].points = BoundedVec::new(points).unwrap();
            doc.profiles = BoundedVec::new(profiles).unwrap();
            doc.revision = DocumentRevision::new(u64::MAX).unwrap();
            doc.validate().unwrap();
            let before = serde_json::to_vec(&doc).unwrap();
            let edit = match field {
                0 | 1 => ProfileAction::SetPreamp {
                    profile,
                    branch: if field == 0 {
                        PreampBranch::Applied
                    } else {
                        PreampBranch::WithoutGain
                    },
                    value: PreampDb::new(edited).unwrap(),
                },
                _ => ProfileAction::SetPoint {
                    profile,
                    point,
                    field: PointField::Gain,
                    value: edited,
                },
            };
            let next = doc.apply_action(&edit).unwrap();
            let saved = next.active_profile().unwrap();
            for value in [
                saved.preamp_applied_db.get(),
                saved.preamp_without_db.get(),
                saved.points.as_slice()[0].gain_db.get(),
            ] {
                assert_eq!(
                    value.to_bits(),
                    original.to_bits(),
                    "field={field} original={original:?} edited={edited:?}"
                );
            }
            assert_eq!(next.revision, doc.revision);
            assert_eq!(saved.revision, doc.active_profile().unwrap().revision);
            assert_eq!(serde_json::to_vec(&next).unwrap(), before);
            next.validate_successor(&doc).unwrap();
        }
    }
}
#[test]
fn eq_settings_defaults_new_duplicate_delete_and_target_persistence() {
    let doc = EqDocument::default();
    doc.validate().unwrap();
    let first = doc.active_profile_id;
    assert!(
        doc.apply_action(&ProfileAction::Delete { profile: first })
            .is_err()
    );
    let flat = doc.active_profile().unwrap();
    assert_eq!(flat.name.as_str(), "Flat");
    assert!(!flat.enabled && !flat.suppress_boosts);
    assert_eq!(flat.target_loudness, TargetLoudness::Minus18Lufs);
    assert_eq!(flat.rg_mode, ReplayGainMode::TrackFallbackAlbum);
    let mut doc = action(&doc, ProfileAction::AddPoint { profile: first });
    doc = action(
        &doc,
        ProfileAction::SetTargetLoudness {
            profile: first,
            target: TargetLoudness::Minus23Lufs,
        },
    );
    doc = action(
        &doc,
        ProfileAction::SetPreamp {
            profile: first,
            branch: PreampBranch::Applied,
            value: PreampDb::new(-3.123456789).unwrap(),
        },
    );
    doc = action(
        &doc,
        ProfileAction::SetPreamp {
            profile: first,
            branch: PreampBranch::WithoutGain,
            value: PreampDb::new(4.5).unwrap(),
        },
    );
    doc = action(
        &doc,
        ProfileAction::SetReplayGainMode {
            profile: first,
            mode: ReplayGainMode::AlbumFallbackTrack,
        },
    );
    doc = action(
        &doc,
        ProfileAction::SetEqEnabled {
            profile: first,
            enabled: true,
        },
    );
    doc = action(
        &doc,
        ProfileAction::SetSuppression {
            profile: first,
            enabled: true,
        },
    );
    let source = doc.active_profile().unwrap().clone();
    doc = action(
        &doc,
        ProfileAction::Duplicate {
            profile: first,
            name: ProfileName::new("Copy 曲").unwrap(),
        },
    );
    let copied = doc.active_profile().unwrap();
    assert_ne!(copied.id, source.id);
    assert_ne!(
        copied.points.as_slice()[0].id,
        source.points.as_slice()[0].id
    );
    assert_eq!(copied.target_loudness, source.target_loudness);
    assert_eq!(copied.preamp_applied_db, source.preamp_applied_db);
    assert_eq!(copied.preamp_without_db, source.preamp_without_db);
    assert_eq!(copied.rg_mode, source.rg_mode);
    assert!(copied.enabled && copied.suppress_boosts);
    assert_eq!(copied.revision.get(), 1);
    doc = action(&doc, ProfileAction::New);
    assert_eq!(doc.active_profile().unwrap().name.as_str(), "Profile 1");
    assert_eq!(
        doc.active_profile().unwrap().target_loudness,
        TargetLoudness::Minus18Lufs
    );
    assert!(!doc.active_profile().unwrap().enabled);
    assert_eq!(
        doc.active_profile().unwrap().rg_mode,
        ReplayGainMode::TrackFallbackAlbum
    );
    assert!(doc.active_profile().unwrap().points.as_slice().is_empty());
    let active = doc.active_profile_id;
    doc = action(&doc, ProfileAction::Delete { profile: active });
    assert_eq!(doc.active_profile_id, first);
    let settings = Settings {
        eq: doc.clone(),
        ..Settings::default()
    };
    let sandbox = Sandbox::new("eq-target-roundtrip");
    settings::save_settings(&sandbox.paths, &settings).unwrap();
    assert_eq!(settings::load_settings(&sandbox.paths).unwrap().eq, doc);
}
#[test]
fn eq_settings_absent_file_uses_new_default_and_existing_disabled_flat_is_preserved() {
    let sandbox = Sandbox::new("eq-first-launch-mode");
    assert!(!sandbox.paths.settings_path().exists());
    let first_launch = settings::load_settings(&sandbox.paths).unwrap();
    assert_eq!(
        first_launch.eq.active_profile().unwrap().rg_mode,
        ReplayGainMode::TrackFallbackAlbum
    );
    assert!(!sandbox.paths.settings_path().exists());
    let mut old = first_launch.clone();
    let mut profiles = old.eq.profiles.into_vec();
    profiles[0].rg_mode = ReplayGainMode::Disabled;
    profiles[0].preamp_without_db = PreampDb::new(0.0).unwrap();
    old.eq.profiles = BoundedVec::new(profiles).unwrap();
    assert!(
        old.eq
            .active_profile()
            .unwrap()
            .is_source_independent_passthrough()
    );
    let original = serde_json::to_vec_pretty(&old).unwrap();
    std::fs::write(sandbox.paths.settings_path(), &original).unwrap();
    let loaded = settings::load_settings(&sandbox.paths).unwrap();
    assert_eq!(loaded, old);
    settings::save_settings(&sandbox.paths, &loaded).unwrap();
    assert_eq!(
        std::fs::read(sandbox.paths.settings_path()).unwrap(),
        original
    );
    let created = action(
        &loaded.eq,
        ProfileAction::NewNamed {
            name: validated_name("New default").unwrap(),
        },
    );
    assert_eq!(
        created.profiles.as_slice()[0],
        old.eq.profiles.as_slice()[0]
    );
    assert_eq!(
        created.active_profile().unwrap().rg_mode,
        ReplayGainMode::TrackFallbackAlbum
    );
}

#[test]
fn eq_settings_named_blank_is_one_structural_revision_and_preserves_saved_profiles() {
    let doc = EqDocument::default();
    let named = ProfileAction::NewNamed {
        name: validated_name("  Blank 曲  ").unwrap(),
    };
    assert!(is_structural(&named));
    let created = doc
        .apply_operation(&ProfileOperation {
            token: OperationToken::new(1).unwrap(),
            base_document_revision: doc.revision,
            action: named,
        })
        .unwrap();
    created.validate_successor(&doc).unwrap();
    assert_eq!(created.revision.get(), doc.revision.get() + 1);
    assert_eq!(created.next_profile_id.get(), doc.next_profile_id.get() + 1);
    assert_eq!(created.next_point_id, doc.next_point_id);
    assert_eq!(created.profiles.as_slice()[0], doc.profiles.as_slice()[0]);
    let blank = created.active_profile().unwrap();
    assert_eq!(blank.id, doc.next_profile_id);
    assert_eq!(blank.revision.get(), 1);
    assert_eq!(blank.name.as_str(), "Blank 曲");
    assert!(!blank.enabled && !blank.suppress_boosts);
    assert!(blank.points.as_slice().is_empty());
    assert_eq!(blank.rg_mode, ReplayGainMode::TrackFallbackAlbum);
    assert_eq!(blank.target_loudness, TargetLoudness::Minus18Lufs);
    assert_eq!(blank.preamp_applied_db.get(), 0.0);
    assert_eq!(blank.preamp_without_db.get(), -10.0);
    // Legacy callers retain automatic naming and the same new-profile defaults.
    let automatic = action(&created, ProfileAction::New);
    assert_eq!(
        automatic.active_profile().unwrap().name.as_str(),
        "Profile 1"
    );
    assert_eq!(
        automatic.active_profile().unwrap().rg_mode,
        ReplayGainMode::TrackFallbackAlbum
    );
}

#[test]
fn eq_settings_named_blank_rejections_are_atomic_and_wait_for_structural_ordering() {
    let doc = EqDocument::default();
    let named = ProfileAction::NewNamed {
        name: validated_name("Named").unwrap(),
    };
    let mut full = doc.clone();
    for _ in 1..MAX_PROFILES {
        full = action(&full, ProfileAction::New);
    }
    let mut exhausted_id = doc.clone();
    exhausted_id.next_profile_id = ProfileId::new(u64::MAX).unwrap();
    let mut exhausted_revision = doc.clone();
    exhausted_revision.revision = DocumentRevision::new(u64::MAX).unwrap();
    for (base, rejected) in [
        (
            doc.clone(),
            ProfileAction::NewNamed {
                name: validated_name("Flat").unwrap(),
            },
        ),
        (full, named.clone()),
        (exhausted_id, named.clone()),
        (exhausted_revision, named.clone()),
    ] {
        let before = base.clone();
        assert!(base.apply_action(&rejected).is_err());
        assert_eq!(base, before);
    }
    let token = OperationToken::new(1).unwrap();
    let mut operation = ProfileOperation {
        token,
        base_document_revision: DocumentRevision::new(doc.revision.get() + 1).unwrap(),
        action: named,
    };
    assert!(doc.apply_operation(&operation).is_err());
    operation.base_document_revision = doc.revision;
    let mut buffer = EqWriteBuffer::default();
    for active in [Some(false), Some(true)] {
        assert!(buffer.stage(&doc, &operation, &[token], active).is_err());
        assert!(buffer.pending().is_none());
    }
    assert_eq!(
        buffer.stage(&doc, &operation, &[token], None).unwrap(),
        (true, None)
    );
    let pending = buffer.pending().unwrap();
    assert!(pending.structural);
    assert_eq!(pending.token, token);
    assert_eq!(pending.document.revision.get(), doc.revision.get() + 1);
    assert_eq!(
        pending.document.active_profile().unwrap().name.as_str(),
        "Named"
    );
}

#[test]
fn eq_settings_saved_modes_and_duplicate_contents_survive_named_blank_and_readback() {
    let sandbox = Sandbox::new("eq-saved-mode-compatibility");
    for mode in [
        ReplayGainMode::Disabled,
        ReplayGainMode::Track,
        ReplayGainMode::Album,
        ReplayGainMode::TrackFallbackAlbum,
        ReplayGainMode::AlbumFallbackTrack,
    ] {
        let mut doc = EqDocument::default();
        let profile = doc.active_profile_id;
        for edit in [
            ProfileAction::SetReplayGainMode { profile, mode },
            ProfileAction::SetTargetLoudness {
                profile,
                target: TargetLoudness::Minus23Lufs,
            },
            ProfileAction::SetEqEnabled {
                profile,
                enabled: true,
            },
            ProfileAction::SetSuppression {
                profile,
                enabled: true,
            },
            ProfileAction::SetPreamp {
                profile,
                branch: PreampBranch::Applied,
                value: PreampDb::new(-3.123456789).unwrap(),
            },
            ProfileAction::SetPreamp {
                profile,
                branch: PreampBranch::WithoutGain,
                value: PreampDb::new(4.5).unwrap(),
            },
            ProfileAction::AddPoint { profile },
            ProfileAction::AddPoint { profile },
        ] {
            doc = action(&doc, edit);
        }
        let point = doc.active_profile().unwrap().points.as_slice()[0].id;
        doc = action(
            &doc,
            ProfileAction::SetPoint {
                profile,
                point,
                field: PointField::Gain,
                value: -0.123456789,
            },
        );
        let settings = Settings {
            eq: doc.clone(),
            ..Settings::default()
        };
        let original = serde_json::to_vec_pretty(&settings).unwrap();
        std::fs::write(sandbox.paths.settings_path(), &original).unwrap();
        let loaded = settings::load_settings(&sandbox.paths).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(loaded.eq.active_profile().unwrap().rg_mode, mode);
        settings::save_settings(&sandbox.paths, &loaded).unwrap();
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            original
        );
        let source = loaded.eq.active_profile().unwrap().clone();
        let blank = action(
            &loaded.eq,
            ProfileAction::NewNamed {
                name: validated_name("Blank").unwrap(),
            },
        );
        assert_eq!(blank.profiles.as_slice()[0], source);
        assert_eq!(
            blank.active_profile().unwrap().rg_mode,
            ReplayGainMode::TrackFallbackAlbum
        );
        let copied = action(
            &blank,
            ProfileAction::Duplicate {
                profile: source.id,
                name: validated_name("Copy 曲").unwrap(),
            },
        );
        copied.validate_successor(&blank).unwrap();
        assert_eq!(
            copied.profiles.as_slice()[..2],
            blank.profiles.as_slice()[..]
        );
        let copy = copied.active_profile().unwrap();
        assert_ne!(copy.id, source.id);
        assert_eq!(copy.name.as_str(), "Copy 曲");
        assert_eq!(copy.revision.get(), 1);
        let mut expected = source.clone();
        expected.id = copy.id;
        expected.name = copy.name.clone();
        expected.revision = copy.revision;
        let mut points = expected.points.into_vec();
        for (index, (point, allocated)) in points.iter_mut().zip(copy.points.as_slice()).enumerate()
        {
            assert_eq!(allocated.id.get(), blank.next_point_id.get() + index as u64);
            assert_ne!(point.id, allocated.id);
            point.id = allocated.id;
        }
        expected.points = BoundedVec::new(points).unwrap();
        assert_eq!(*copy, expected);
        let committed = Settings {
            eq: copied,
            ..loaded
        };
        settings::save_settings(&sandbox.paths, &committed).unwrap();
        assert_eq!(settings::load_settings(&sandbox.paths).unwrap(), committed);
    }
}

#[test]
fn eq_settings_names_exact_unicode_case_trim_and_duplicates() {
    for bad in [
        "",
        " \t ",
        "x\0y",
        "a\nb",
        "\u{7f}",
        &"a".repeat(65),
        &"😀".repeat(65),
    ] {
        assert!(validated_name(bad).is_err(), "{bad:?}");
    }
    assert_eq!(validated_name("  曲é  ").unwrap().as_str(), "曲é");
    assert_eq!(
        validated_name(&"😀".repeat(64)).unwrap().as_str().len(),
        256
    );
    let doc = action(&EqDocument::default(), ProfileAction::New);
    assert!(
        doc.apply_action(&ProfileAction::Rename {
            profile: doc.active_profile_id,
            name: validated_name(" Flat ").unwrap()
        })
        .is_err()
    );
    let doc = rename(&doc, doc.active_profile_id, "flat");
    let doc = action(&doc, ProfileAction::New);
    let doc = rename(&doc, doc.active_profile_id, "é");
    let doc = action(&doc, ProfileAction::New);
    let doc = rename(&doc, doc.active_profile_id, "e\u{301}");
    doc.validate().unwrap();
}
#[test]
fn eq_settings_noop_stale_revision_and_exhaustion_are_atomic() {
    let mut doc = EqDocument::default();
    let id = doc.active_profile_id;
    doc.revision = DocumentRevision::new(u64::MAX).unwrap();
    assert_eq!(action(&doc, ProfileAction::Select { profile: id }), doc);
    assert_eq!(rename(&doc, id, "Flat"), doc);
    assert!(
        doc.apply_action(&ProfileAction::SetEqEnabled {
            profile: id,
            enabled: true
        })
        .is_err()
    );
    let mut doc = EqDocument::default();
    let op = ProfileOperation {
        token: OperationToken::new(1).unwrap(),
        base_document_revision: DocumentRevision::new(2).unwrap(),
        action: ProfileAction::New,
    };
    assert!(doc.apply_operation(&op).is_err());
    doc.next_profile_id = ProfileId::new(u64::MAX).unwrap();
    let before = doc.clone();
    assert!(doc.apply_action(&ProfileAction::New).is_err());
    assert_eq!(doc, before);
    doc.next_point_id = PointId::new(u64::MAX).unwrap();
    assert!(
        doc.apply_action(&ProfileAction::AddPoint { profile: id })
            .is_err()
    );
    let mut profiles = doc.profiles.into_vec();
    profiles[0].revision = ProfileRevision::new(u64::MAX).unwrap();
    doc.profiles = BoundedVec::new(profiles).unwrap();
    doc.revision = DocumentRevision::new(u64::MAX).unwrap();
    assert!(
        doc.apply_action(&ProfileAction::SetSuppression {
            profile: id,
            enabled: true
        })
        .is_err()
    );
}
#[test]
fn eq_settings_points_capacity_stable_order_exact_precision_and_bad_scalars() {
    let mut doc = EqDocument::default();
    let id = doc.active_profile_id;
    for _ in 0..32 {
        doc = action(&doc, ProfileAction::AddPoint { profile: id });
    }
    assert!(
        doc.apply_action(&ProfileAction::AddPoint { profile: id })
            .is_err()
    );
    let ids: Vec<_> = doc
        .active_profile()
        .unwrap()
        .points
        .as_slice()
        .iter()
        .map(|p| p.id)
        .collect();
    assert!(ids.windows(2).all(|ids| ids[0] < ids[1]));
    let point = ids[0];
    for (field, bad) in [
        (PointField::Frequency, f64::NAN),
        (PointField::Frequency, 19.99),
        (PointField::Frequency, 20000.01),
        (PointField::Gain, f64::INFINITY),
        (PointField::Gain, -24.01),
        (PointField::Q, 0.09),
        (PointField::Q, 20.01),
    ] {
        let before = doc.clone();
        assert!(
            doc.apply_action(&ProfileAction::SetPoint {
                profile: id,
                point,
                field,
                value: bad
            })
            .is_err()
        );
        assert_eq!(doc, before);
    }
    doc = action(
        &doc,
        ProfileAction::SetPoint {
            profile: id,
            point,
            field: PointField::Frequency,
            value: 20000.0,
        },
    );
    assert_eq!(
        doc.active_profile()
            .unwrap()
            .points
            .as_slice()
            .last()
            .unwrap()
            .id,
        point
    );
    doc = action(
        &doc,
        ProfileAction::SetPoint {
            profile: id,
            point,
            field: PointField::Frequency,
            value: 1000.0,
        },
    );
    // Equal-frequency order retains its previous order, rather than ID sorting.
    assert_eq!(
        doc.active_profile()
            .unwrap()
            .points
            .as_slice()
            .last()
            .unwrap()
            .id,
        point
    );
    doc = action(
        &doc,
        ProfileAction::SetPoint {
            profile: id,
            point,
            field: PointField::Gain,
            value: -0.123456789012345,
        },
    );
    let same = action(
        &doc,
        ProfileAction::SetPoint {
            profile: id,
            point,
            field: PointField::Gain,
            value: -0.123456789012345,
        },
    );
    assert_eq!(same, doc);
    doc = action(&doc, ProfileAction::DeletePoint { profile: id, point });
    assert!(
        doc.apply_action(&ProfileAction::DeletePoint { profile: id, point })
            .is_err()
    );
}
#[test]
fn eq_settings_profile_capacity_creation_order_and_global_id_validation() {
    let mut doc = EqDocument::default();
    for _ in 1..8 {
        doc = action(&doc, ProfileAction::New);
    }
    assert!(doc.apply_action(&ProfileAction::New).is_err());
    assert!(
        doc.apply_action(&ProfileAction::Duplicate {
            profile: doc.active_profile_id,
            name: validated_name("copy").unwrap()
        })
        .is_err()
    );
    let first = doc.profiles.as_slice()[0].id;
    let last = doc.active_profile_id;
    let doc = action(&doc, ProfileAction::Delete { profile: first });
    assert_eq!(doc.active_profile_id, last);
    let mut broken = doc.clone();
    broken.active_profile_id = ProfileId::new(100).unwrap();
    assert!(broken.validate().is_err());
    let mut profiles = doc.profiles.clone().into_vec();
    profiles[1].id = profiles[0].id;
    broken = doc.clone();
    broken.profiles = BoundedVec::new(profiles).unwrap();
    assert!(broken.validate().is_err());
}
#[test]
fn eq_settings_current_only_required_eq_preserves_incompatible_bytes() {
    let sandbox = Sandbox::new("eq-schema-five");
    let settings = Settings::default();
    assert_eq!(
        settings.schema_version,
        crate::settings::SETTINGS_SCHEMA_VERSION
    );
    let mut cases = vec![];
    let current = serde_json::to_value(&settings).unwrap();
    for schema in [0, 1, 2, 3, 4, 5, 7, 99] {
        let mut old = current.clone();
        old["schema_version"] = schema.into();
        cases.push(old);
    }
    let mut missing = current.clone();
    missing.as_object_mut().unwrap().remove("eq");
    cases.push(missing);
    let mut missing_mode = current.clone();
    missing_mode["eq"]["profiles"][0]
        .as_object_mut()
        .unwrap()
        .remove("rg_mode");
    cases.push(missing_mode);
    for bad in [serde_json::Value::Null, "unknown".into()] {
        let mut invalid_mode = current.clone();
        invalid_mode["eq"]["profiles"][0]["rg_mode"] = bad;
        cases.push(invalid_mode);
    }
    let mut zero = current.clone();
    zero["eq"]["next_profile_id"] = 0.into();
    cases.push(zero);
    let mut extra = current.clone();
    extra["eq"]["unknown"] = true.into();
    cases.push(extra);
    let mut unsorted = current.clone();
    unsorted["eq"]["profiles"][0]["name"] = " Flat ".into();
    cases.push(unsorted);
    for case in cases {
        let original = serde_json::to_vec(&case).unwrap();
        std::fs::write(sandbox.paths.settings_path(), &original).unwrap();
        assert!(settings::load_settings(&sandbox.paths).is_err());
        assert!(settings::save_settings(&sandbox.paths, &settings).is_err());
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            original
        );
    }
}
#[test]
fn eq_settings_maximum_escaped_complete_document_refuses_atomically() {
    use crate::library_fields::{FieldId, MAX_SELECTORS, NativeFamily, NativeSelector};
    use crate::settings::metadata::MetadataSettings;
    let sandbox = Sandbox::new("eq-escaped-budget");
    let original = Settings::default();
    settings::save_settings(&sandbox.paths, &original).unwrap();
    let old = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let mut doc = EqDocument::default();
    let first = doc.active_profile_id;
    for _ in 0..32 {
        doc = action(&doc, ProfileAction::AddPoint { profile: first });
    }
    for n in 1..8 {
        doc = action(
            &doc,
            ProfileAction::Duplicate {
                profile: first,
                name: validated_name(&format!("{n}{}", "\"\\".repeat(31))).unwrap(),
            },
        );
    }
    let mut maximum = Settings {
        eq: doc,
        ..original.clone()
    };
    // Keep 32 escaped descriptions, distributed across two valid field groups.
    // The current registry admits only 16 candidates per field/family.
    assert_eq!(MAX_SELECTORS, 16);
    let mut registry = maximum.metadata.registry().unwrap();
    for id in [FieldId::ARTIST, FieldId::ALBUM] {
        let field = registry.fields.iter_mut().find(|f| f.id == id).unwrap();
        field.selectors[NativeFamily::Id3v2.index()] = (0..MAX_SELECTORS)
            .map(|n| NativeSelector::Id3UserText {
                description: format!("{n:02}{}", "\u{1}".repeat(126)),
            })
            .collect();
    }
    maximum.metadata = MetadataSettings::from_registry(registry.clone()).unwrap();
    assert_eq!(maximum.eq.profiles.as_slice().len(), 8);
    assert!(
        maximum
            .eq
            .profiles
            .as_slice()
            .iter()
            .all(|p| p.points.as_slice().len() == 32)
    );
    maximum.validate().unwrap();
    let mut raw = serde_json::to_vec_pretty(&maximum).unwrap();
    raw.push(b'\n');
    println!(
        "Maximum escaped 8x32 complete settings bytes={} limit={}",
        raw.len(),
        settings::MAX_SETTINGS_BYTES
    );
    assert!(raw.len() > settings::MAX_SETTINGS_BYTES);
    assert!(settings::serialized_settings(&maximum).is_err());
    assert!(settings::save_settings(&sandbox.paths, &maximum).is_err());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), old);
    assert_eq!(settings::load_settings(&sandbox.paths).unwrap(), original);
    // Keep every profile/point and exercise the inclusive encoded boundary.
    // Derive padding from the actual complete serialization, including the
    // selected RG wire spelling. Each control-to-ASCII exchange saves 5 bytes;
    // each escaped name character exchanged below saves one further byte.
    let excess = raw.len() - settings::MAX_SETTINGS_BYTES;
    let controls = excess / 5;
    assert!(controls <= 2 * MAX_SELECTORS * 126);
    let mut remaining = controls;
    for id in [FieldId::ARTIST, FieldId::ALBUM] {
        let field = registry.fields.iter_mut().find(|f| f.id == id).unwrap();
        let selectors = &mut field.selectors[NativeFamily::Id3v2.index()];
        assert_eq!(selectors.len(), 16);
        for (n, selector) in selectors.iter_mut().enumerate() {
            let count = remaining.min(126);
            remaining -= count;
            *selector = NativeSelector::Id3UserText {
                description: format!("{n:02}{}{}", "a".repeat(count), "\u{1}".repeat(126 - count)),
            };
        }
    }
    assert_eq!(remaining, 0);
    maximum.metadata = MetadataSettings::from_registry(registry).unwrap();
    let mut profiles = maximum.eq.profiles.clone().into_vec();
    let last = profiles.last_mut().unwrap();
    let mut replaced = 0;
    let name: String = last
        .name
        .as_str()
        .chars()
        .map(|character| {
            if replaced < excess % 5 && matches!(character, '"' | '\\') {
                replaced += 1;
                'a'
            } else {
                character
            }
        })
        .collect();
    last.name = validated_name(&name).unwrap();
    maximum.eq.profiles = BoundedVec::new(profiles).unwrap();
    maximum.validate().unwrap();
    let bytes = settings::serialized_settings(&maximum).unwrap();
    assert_eq!(bytes.len(), settings::MAX_SETTINGS_BYTES);
    settings::save_settings(&sandbox.paths, &maximum).unwrap();
    assert_eq!(settings::load_settings(&sandbox.paths).unwrap(), maximum);
    let mut overflow = maximum.clone();
    let mut profiles = overflow.eq.profiles.into_vec();
    let last = profiles.last_mut().unwrap();
    last.name = validated_name(&format!("{}a", last.name.as_str())).unwrap();
    overflow.eq.profiles = BoundedVec::new(profiles).unwrap();
    overflow.validate().unwrap();
    assert_eq!(
        serde_json::to_vec_pretty(&overflow).unwrap().len() + 1,
        settings::MAX_SETTINGS_BYTES + 1
    );
    assert!(settings::serialized_settings(&overflow).is_err());
    assert!(settings::save_settings(&sandbox.paths, &overflow).is_err());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
#[test]
fn eq_settings_exact_readback_resolves_lost_ack_without_replacement() {
    let sandbox = Sandbox::new("eq-readback");
    let guard = InstallationGuard::acquire(&sandbox.paths).unwrap();
    let previous = Settings::default();
    assert!(matches!(
        settings::save_settings_confirmed(&sandbox.paths, &previous, &guard),
        settings::ConfirmedSave::Durable
    ));
    let candidate = Settings {
        eq: action(&previous.eq, ProfileAction::New),
        volume_percent: 43,
        ..previous.clone()
    };
    assert!(matches!(
        settings::resolve_settings_readback(&sandbox.paths, &guard, &candidate, Some(&previous)),
        settings::ConfirmedSave::Rejected(_)
    ));
    assert!(matches!(
        settings::save_settings_confirmed(&sandbox.paths, &candidate, &guard),
        settings::ConfirmedSave::Durable
    ));
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    assert!(matches!(
        settings::resolve_settings_readback(&sandbox.paths, &guard, &candidate, Some(&previous)),
        settings::ConfirmedSave::Durable
    ));
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
    let unrelated = Settings {
        volume_percent: 44,
        ..candidate.clone()
    };
    settings::save_settings_owned(&sandbox.paths, &unrelated, &guard).unwrap();
    assert!(matches!(
        settings::resolve_settings_readback(&sandbox.paths, &guard, &candidate, Some(&previous)),
        settings::ConfirmedSave::Uncertain(_)
    ));
    std::fs::write(sandbox.paths.settings_path(), b"incompatible preserved").unwrap();
    assert!(matches!(
        settings::resolve_settings_readback(&sandbox.paths, &guard, &candidate, Some(&previous)),
        settings::ConfirmedSave::Uncertain(_)
    ));
    assert!(matches!(
        settings::save_settings_confirmed(&sandbox.paths, &candidate, &guard),
        settings::ConfirmedSave::Rejected(_)
    ));
}
#[test]
fn eq_settings_buffer_uses_aggregate_reservations_and_coalesces_complete_ordinary_edits() {
    let desired = EqDocument::default();
    let profile = desired.active_profile_id;
    let tokens: Vec<_> = (1..=5).map(|n| OperationToken::new(n).unwrap()).collect();
    let operation = |token, revision, action| ProfileOperation {
        token,
        base_document_revision: revision,
        action,
    };
    let mut buffer = EqWriteBuffer::default();
    let first = operation(
        tokens[0],
        desired.revision,
        ProfileAction::SetEqEnabled {
            profile,
            enabled: true,
        },
    );
    assert!(
        buffer
            .stage(&desired, &first, &tokens, Some(false))
            .is_err()
    );
    assert!(buffer.stage(&desired, &first, &[], Some(false)).is_err());
    assert_eq!(
        buffer
            .stage(&desired, &first, &tokens[..4], Some(false))
            .unwrap(),
        (true, None)
    );
    let second = operation(
        tokens[1],
        buffer.pending().unwrap().document.revision,
        ProfileAction::SetTargetLoudness {
            profile,
            target: TargetLoudness::Minus23Lufs,
        },
    );
    assert_eq!(
        buffer
            .stage(&desired, &second, &tokens[..4], Some(false))
            .unwrap(),
        (true, Some(tokens[0]))
    );
    let pending = buffer.pending().unwrap();
    assert!(pending.document.active_profile().unwrap().enabled);
    assert_eq!(
        pending.document.active_profile().unwrap().target_loudness,
        TargetLoudness::Minus23Lufs
    );
    let structural = operation(tokens[2], pending.document.revision, ProfileAction::New);
    assert!(
        buffer
            .stage(&desired, &structural, &tokens[..4], None)
            .is_err()
    );
    let taken = buffer.take().unwrap();
    assert_eq!(taken.token, tokens[1]);
    let structural = operation(tokens[2], taken.document.revision, ProfileAction::New);
    assert!(
        buffer
            .stage(&taken.document, &structural, &tokens[..4], Some(false))
            .is_err()
    );
    assert!(
        buffer
            .stage(&taken.document, &structural, &tokens[..4], None)
            .unwrap()
            .0
    );
    let scalar = operation(
        tokens[3],
        buffer.pending().unwrap().document.revision,
        ProfileAction::SetSuppression {
            profile,
            enabled: true,
        },
    );
    assert!(
        buffer
            .stage(&taken.document, &scalar, &tokens[..4], None)
            .is_err()
    );
    buffer.take();
    assert!(
        buffer
            .stage(&taken.document, &scalar, &tokens[..4], Some(true))
            .is_err()
    );
}
#[test]
fn eq_settings_successor_rejects_retired_ids_and_counter_rollback() {
    let first = EqDocument::default();
    let added = action(&first, ProfileAction::New);
    let retired = action(
        &added,
        ProfileAction::Delete {
            profile: added.active_profile_id,
        },
    );
    let mut resurrected = added.clone();
    resurrected.revision = DocumentRevision::new(retired.revision.get() + 1).unwrap();
    assert!(resurrected.validate_successor(&retired).is_err());
    let mut rollback = retired.clone();
    rollback.next_profile_id = first.next_profile_id;
    rollback.revision = DocumentRevision::new(retired.revision.get() + 1).unwrap();
    assert!(rollback.validate_successor(&retired).is_err());
    let profile = retired.active_profile_id;
    let points = action(&retired, ProfileAction::AddPoint { profile });
    let oldpoint = points.active_profile().unwrap().points.as_slice()[0].id;
    let removed = action(
        &points,
        ProfileAction::DeletePoint {
            profile,
            point: oldpoint,
        },
    );
    let mut resurrected = points.clone();
    resurrected.revision = DocumentRevision::new(removed.revision.get() + 1).unwrap();
    let mut profiles = resurrected.profiles.into_vec();
    profiles[0].revision =
        ProfileRevision::new(removed.active_profile().unwrap().revision.get() + 1).unwrap();
    resurrected.profiles = BoundedVec::new(profiles).unwrap();
    assert!(resurrected.validate_successor(&removed).is_err());
    let valid = action(&removed, ProfileAction::New);
    valid.validate_successor(&removed).unwrap();
}
#[test]
fn eq_settings_duplicate_point_exhaustion_does_not_partially_allocate() {
    let mut doc = EqDocument::default();
    let profile = doc.active_profile_id;
    for _ in 0..2 {
        doc = action(&doc, ProfileAction::AddPoint { profile });
    }
    doc.next_point_id = PointId::new(u64::MAX - 1).unwrap();
    let before = doc.clone();
    assert!(
        doc.apply_action(&ProfileAction::Duplicate {
            profile,
            name: validated_name("copy").unwrap()
        })
        .is_err()
    );
    assert_eq!(doc, before);
    let mut profiles = doc.profiles.clone().into_vec();
    let mut points = profiles[0].points.clone().into_vec();
    points[1].id = points[0].id;
    profiles[0].points = BoundedVec::new(points).unwrap();
    doc.profiles = BoundedVec::new(profiles).unwrap();
    assert!(doc.validate().is_err());
}
