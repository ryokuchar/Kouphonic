//! ABI-2 focused graph controls, preserving the historical P1a source separately.
use kouphonic_ffmpeg_host::{
    Manifest, Node, graph,
    pe::{Export, Image, Import},
};
use std::collections::BTreeMap;
fn node(name: &str) -> Node {
    Node {
        name: name.into(),
        sha256: "A".repeat(64),
        bytes: 1024,
        image: Image {
            machine: 0x8664,
            imports: Vec::new(),
            exports: BTreeMap::from([
                (
                    "kp_ffmpeg_get_api".into(),
                    Export {
                        executable: true,
                        forward: None,
                    },
                ),
                (
                    "data".into(),
                    Export {
                        executable: false,
                        forward: None,
                    },
                ),
            ]),
        },
        dynamic: Vec::new(),
    }
}
fn set() -> Manifest {
    let mut adapter = node("adapter.dll");
    adapter.image.imports.push(Import {
        dll: "leaf.dll".into(),
        symbol: "data".into(),
        delay: false,
    });
    Manifest {
        set_id: "test".into(),
        abi: kouphonic_ffmpeg_abi::ABI_VERSION,
        adapter: "adapter.dll".into(),
        nodes: vec![adapter, node("leaf.dll")],
        os: vec!["kernel32.dll".into()],
        sdk_manifest_sha256: "A".repeat(64),
    }
}
#[test]
fn private_graph_leaf_first_data_is_not_code() {
    let m = set();
    assert_eq!(graph(&m).unwrap(), vec![1, 0]);
    let mut m = set();
    m.nodes[0]
        .image
        .exports
        .get_mut("kp_ffmpeg_get_api")
        .unwrap()
        .executable = false;
    assert!(graph(&m).is_err());
}
#[test]
fn all_edge_classes_and_classifications_fail_closed() {
    for delay in [false, true] {
        let mut m = set();
        m.nodes[1].image.imports.push(Import {
            dll: "unreviewed.dll".into(),
            symbol: "go".into(),
            delay,
        });
        assert!(graph(&m).is_err());
    }
    let mut m = set();
    m.nodes[1].dynamic.push("plugin.dll".into());
    assert!(graph(&m).is_err());
    let mut m = set();
    m.nodes[1].image.exports.get_mut("data").unwrap().forward = Some("unknown.go".into());
    assert!(graph(&m).is_err());
    let mut m = set();
    m.os.push("vendorcrt.dll".into());
    assert!(graph(&m).is_err());
    let mut m = set();
    m.nodes[1].name = "kernel32.dll".into();
    assert!(graph(&m).is_err());
}
#[test]
fn duplicates_cycles_architecture_and_missing_exports_reject() {
    let mut m = set();
    m.nodes[0].image.exports.remove("kp_ffmpeg_get_api");
    assert!(graph(&m).is_err());
    let mut m = set();
    m.abi = 999;
    assert!(graph(&m).is_err());
    let mut m = set();
    m.nodes.push(m.nodes[1].clone());
    assert!(graph(&m).is_err());
    let mut m = set();
    m.nodes[1].image.imports.push(Import {
        dll: "adapter.dll".into(),
        symbol: "data".into(),
        delay: false,
    });
    assert!(graph(&m).is_err());
    let mut m = set();
    m.nodes[1].image.machine = 0x14c;
    assert!(graph(&m).is_err());
    let mut m = set();
    m.nodes[1].image.exports.clear();
    assert!(graph(&m).is_err());
}
#[test]
fn parser_rejects_truncated_images_without_panics() {
    for n in [0, 1, 64, 4096] {
        assert!(kouphonic_ffmpeg_host::pe::inspect(&vec![0u8; n]).is_err());
    }
}

#[test]
fn retired_abi_one_cannot_admit_a_current_graph() {
    let mut m = set();
    m.abi = 1;
    assert!(graph(&m).is_err());
}
