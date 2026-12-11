//! Finite matched Release component probe. Workload/order lives in the packet.
use super::*;
use crate::{
    page::PageBudget,
    performance_support::{allocations, observation},
    test_support::Sandbox,
};
use std::{hint::black_box, sync::atomic::AtomicBool, time::Instant};

fn tags(kind: &str, index: usize) -> (String, String, String) {
    match kind {
        "short" => (format!("Title {index:06}"), "Artist".into(), "Album".into()),
        "unicode" => (
            format!(
                "ÄÉ音😀{index:06}{}",
                (0..80)
                    .map(|n| char::from_u32(0x10000 + n + (index as u32 % 200)).unwrap())
                    .collect::<String>()
            ),
            "ARtist 音😀".into(),
            "Álbum _%\n曲".into(),
        ),
        "repeated" => ("😀".repeat(800), "A".repeat(300), "音".repeat(300)),
        _ => panic!("unknown frozen workload"),
    }
}
fn row(kind: &str, index: usize) -> import::ImportRow {
    let (title, artist, album) = tags(kind, index);
    let source = crate::import_source::IdentifiedSource {
        path: std::path::PathBuf::from("D:/Synthetic/not-opened.wav"),
        path_bytes: format!("D:\\Synthetic\\音{index}.wav")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
        path_key: format!("identity-{index}").into_bytes(),
        size: 88244,
        mtime_ns: 7,
    };
    crate::import::tests::performance_row(
        source,
        crate::metadata::Metadata {
            title,
            artist,
            album,
            date: "2026-10-13".into(),
            duration_ms: 1000,
            duration_frames: 44100,
            sample_rate: 44100,
            channels: 2,
            bits_per_sample: 16,
        },
    )
}

fn seed_technical_cache(db: &Database, kind: &str, count: usize) {
    use crate::metadata::technical as t;
    db.runtime_transaction(|tx| {
        let mut lookup = tx.prepare_cached("SELECT id FROM tracks WHERE path_key=?1")?;
        for index in 0..count {
            let row = row(kind, index);
            let id: i64 = lookup.query_row([&row.path_key], |record| record.get(0))?;
            let facts = t::Facts {
                format_revision: t::FORMAT_REVISION,
                object_key: row.path_key,
                file_bytes: row.file_bytes.unwrap() as u64,
                modified_ns: row.modified_ns.unwrap(),
                stream: t::Stream {
                    backend: t::Backend::Symphonia,
                    container: t::Container::Wave,
                    codec: t::Codec::Pcm,
                    profile: 0,
                    stream_id: 0,
                    stream_index: 0,
                    stream_count: 1,
                    default_audio_count: 0,
                    sample_rate: 44100,
                    channel_mask: 3,
                    native: t::Native::Integer {
                        signed: true,
                        container_bits: 16,
                        valid_bits: 16,
                    },
                    total_kind: t::TotalKind::Declared,
                    total_frames: Some(44100),
                    trim: t::Trim::None,
                    timebase_num: 1,
                    timebase_den: 44100,
                    capability_revision: 1,
                    spec_revision: 1,
                },
            };
            super::technical::replace(tx, id, &facts)?;
        }
        Ok(())
    })
    .unwrap();
}
fn distribution(mut samples: Vec<f64>) -> serde_json::Value {
    samples.sort_by(f64::total_cmp);
    serde_json::json!({"n":samples.len(),"median_ms":samples[samples.len()/2],"p95_ms":samples[(samples.len()*95).div_ceil(100)-1],"max_ms":samples[samples.len()-1]})
}
fn timed<T>(action: impl FnOnce() -> T) -> (T, serde_json::Value) {
    let (_, cpu_before) = observation();
    let started = Instant::now();
    let result = action();
    let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
    let (memory, cpu_after) = observation();
    (
        result,
        serde_json::json!({"wall_ms":wall_ms,"raw_cpu_ticks":cpu_after-cpu_before,"memory":memory}),
    )
}

#[test]
#[ignore = "Matched Release component performance probe; explicitly selected only"]
fn matched_components() {
    if cfg!(debug_assertions) {
        panic!("Release only");
    }
    let kind = std::env::var("KOUPHONIC_ROUND3_KIND").unwrap();
    let count: usize = std::env::var("KOUPHONIC_ROUND3_ROWS")
        .unwrap()
        .parse()
        .unwrap();
    assert!([1000, 10000].contains(&count));
    let sandbox = Sandbox::new("round3-component");
    let (memory_before, _) = observation();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let path = "D:\\Synthetic"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let scan = db.begin_root(b"synthetic-root", &path).unwrap();
    let cancel = AtomicBool::new(false);
    // Warm all deterministic key paths equally before timed work. Warm database
    // statements in a disposable root-free 32-row batch, then clear it.
    let warm = (0..32).map(|i| row(&kind, i)).collect::<Vec<_>>();
    db.apply_batch(&warm, None, &cancel).unwrap();
    db.c().execute("DELETE FROM tracks", []).unwrap();
    for i in 0..1000 {
        let r = row(&kind, i % 32);
        black_box(sort_keys::decode(&sort_keys::encode(&r.title)).unwrap());
        black_box(sort_keys::decode_ordered(&sort_keys::ordered(&r.title)).unwrap());
    }
    let ((), construction) = timed(|| {
        for i in 0..20000 {
            black_box(row(&kind, i % 1000));
        }
    });
    let (_, construction_calls, construction_requested_bytes) = allocations(|| {
        for i in 0..1000 {
            black_box(row(&kind, i));
        }
    });
    let mut batch_latencies = Vec::new();
    let mut max_batch_owned = 0;
    let ((), mutation) = timed(|| {
        for start in (0..count).step_by(import::MAX_IMPORT_ROWS) {
            let rows = (start..(start + import::MAX_IMPORT_ROWS).min(count))
                .map(|i| row(&kind, i))
                .collect::<Vec<_>>();
            let owned = std::mem::size_of::<Vec<import::ImportRow>>()
                + (rows.capacity() - rows.len()) * std::mem::size_of::<import::ImportRow>()
                + rows
                    .iter()
                    .map(import::ImportRow::owned_bytes)
                    .sum::<usize>();
            max_batch_owned = max_batch_owned.max(owned);
            assert!(owned <= import::MAX_IMPORT_BATCH_BYTES);
            let started = Instant::now();
            assert_eq!(
                db.apply_batch(&rows, Some(scan), &cancel).unwrap(),
                rows.len()
            );
            batch_latencies.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        db.complete_root(scan).unwrap();
    });
    // Projection-only fixture rows do not qualify as unchanged observations.
    // Install matching synthetic facts outside the measured projection writes.
    seed_technical_cache(&db, &kind, count);
    let ((), unchanged) = timed(|| {
        let scan = db.begin_root(b"synthetic-root", &path).unwrap();
        for start in (0..count).step_by(import::MAX_IMPORT_ROWS) {
            let rows = (start..(start + import::MAX_IMPORT_ROWS).min(count))
                .map(|i| row(&kind, i))
                .collect::<Vec<_>>();
            for r in &rows {
                assert!(
                    db.unchanged(&r.path_key, 88244, 7, &r.original_path)
                        .unwrap()
                );
            }
            let keys = rows.into_iter().map(|r| r.path_key).collect::<Vec<_>>();
            db.touch_seen_batch(&keys, Some(scan), &cancel).unwrap();
        }
        db.complete_root(scan).unwrap();
        assert!(db.missing_candidates(scan).unwrap().is_empty());
    });
    let ((), revisions) = timed(|| {
        for _ in 0..20000 {
            black_box(db.revision().unwrap());
        }
    });
    let title = row(&kind, 0).title;
    let ((), keys) = timed(|| {
        for _ in 0..100000 {
            black_box(sort_keys::decode(&sort_keys::encode(&title)).unwrap());
            black_box(sort_keys::decode_ordered(&sort_keys::ordered(&title)).unwrap());
        }
    });
    let (
        (encoded_capacity, ordered_capacity, decoded_capacity, decoded_order_capacity),
        key_calls,
        key_requested_bytes,
    ) = allocations(|| {
        let encoded = sort_keys::encode(&title);
        let ordered = sort_keys::ordered(&title);
        let decoded = sort_keys::decode(&encoded).unwrap();
        let decoded_order = sort_keys::decode_ordered(&ordered).unwrap();
        (
            encoded.capacity(),
            ordered.capacity(),
            decoded.capacity(),
            decoded_order.capacity(),
        )
    });
    let budget = PageBudget::new();
    let mut page_samples = Vec::new();
    let ((), queries) = timed(|| {
        for _ in 0..50 {
            let started = Instant::now();
            for column in [
                crate::query::SortColumn::Title,
                crate::query::SortColumn::Artist,
                crate::query::SortColumn::Album,
                crate::query::SortColumn::Date,
            ] {
                for direction in [Direction::Ascending, Direction::Descending] {
                    let query = Query::ordered("", column, direction).unwrap();
                    let page = db.page(&query, 0, budget.reserve().unwrap(), 1).unwrap();
                    assert_eq!(page.rows().len(), 128);
                    let source = db
                        .source_ordered(page.rows()[0].id(), column)
                        .unwrap()
                        .unwrap();
                    black_box(
                        db.neighbor(&query, &source.anchor, Navigation::Next)
                            .unwrap(),
                    );
                }
            }
            page_samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    });
    assert_eq!(
        db.count(&Query::new("", Direction::Ascending).unwrap())
            .unwrap(),
        count as u64
    );
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM track_dates", [], |r| r
                .get::<_, usize>(0))
            .unwrap(),
        count
    );
    let revision = db.revision().unwrap();
    let (steady, _) = observation();
    db.close().unwrap();
    let (closed, _) = observation();
    let (reopened, reopen) = timed(|| Database::open(sandbox.paths.clone()).unwrap());
    assert_eq!(reopened.revision().unwrap(), revision);
    reopened.close().unwrap();
    println!(
        "ROUND3_COMPONENT {}",
        serde_json::json!({"kind":kind,"rows":count,"construction":construction,"construction_allocations":{"rows":1000,"calls":construction_calls,"requested_bytes":construction_requested_bytes},"mutation":mutation,"batch_latency":distribution(batch_latencies),"max_batch_owned_bytes":max_batch_owned,"unchanged":unchanged,"revisions":revisions,"keys":keys,"key_allocations":{"calls":key_calls,"requested_bytes":key_requested_bytes,"encoded_capacity":encoded_capacity,"ordered_capacity":ordered_capacity,"decoded_capacity":decoded_capacity,"decoded_order_capacity":decoded_order_capacity},"queries":queries,"query_round_latency":distribution(page_samples),"steady":steady,"after_close":closed,"before":memory_before,"reopen":reopen,"cpu_calibration":crate::performance_support::cpu_calibration(),"scope":"Synthetic bounded SQLite DELETE/FULL transactions; mutation measures projection writes, with current technical facts seeded separately before the unchanged and source-query phases; allocation requests are thread-local Rust only"})
    );
    drop(sandbox);
}
