//! Optional native startup gate. Integrators must call on the original main
//! startup thread before COM/UI/third-party workers and serialize other loaders.
//! A trusted installation is assumed; this is not hostile injection containment.
pub mod pe;
pub mod source_final;
#[cfg(windows)]
mod windows;
mod startup_scratch;
#[cfg(windows)]
pub use windows::{Installation, StartupGate, hash};

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Node {
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
    pub image: pe::Image,
    pub dynamic: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Manifest {
    pub set_id: String,
    pub abi: u32,
    pub adapter: String,
    pub nodes: Vec<Node>,
    pub os: Vec<String>,
    pub sdk_manifest_sha256: String,
}
pub fn approved() -> Result<Manifest, String> {
    #[cfg(not(feature = "backend-verification"))]
    let bytes = include_bytes!("approved-set.json").as_slice();
    #[cfg(feature = "backend-verification")]
    let bytes = include_bytes!("backend-verification-set.json").as_slice();
    serde_json::from_slice(bytes).map_err(|e| format!("No compiled approved set: {e}"))
}
#[cfg(feature = "verification")]
pub fn fixture_approved() -> Result<Manifest, String> {
    serde_json::from_slice(include_bytes!("fixture-set.json")).map_err(|e| e.to_string())
}
// Exact OS basenames audited for this Windows 11 x64 tuple. No prefix exemption,
// third-party CRT exemption, or copying Windows modules into the private set.
pub fn audited_os(name: &str) -> bool {
    matches!(
        name,
        "kernel32.dll"
            | "ntdll.dll"
            | "msvcrt.dll"
            | "bcrypt.dll"
            | "advapi32.dll"
            | "ws2_32.dll"
            | "userenv.dll"
            | "api-ms-win-core-synch-l1-2-0.dll"
    )
}
fn basename(n: &str) -> bool {
    n.ends_with(".dll")
        && n.len() <= 128
        && n.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_.".contains(&c))
        && !n.contains("..")
}
/// Validate the full private DAG and every imported/forwarded private symbol.
/// Hashes additionally bind executable code and all export DATA bytes/layouts.
pub fn graph(m: &Manifest) -> Result<Vec<usize>, String> {
    if m.abi != kouphonic_ffmpeg_abi::ABI_VERSION || m.nodes.is_empty() || m.nodes.len() > 32 {
        return Err("Set ABI/node count".into());
    }
    let mut names = BTreeMap::new();
    for (i, n) in m.nodes.iter().enumerate() {
        if !basename(&n.name)
            || audited_os(&n.name)
            || names.insert(n.name.clone(), i).is_some()
            || n.image.machine != 0x8664
            || n.bytes > 64 * 1024 * 1024
            || n.sha256.len() != 64
            || !n.sha256.bytes().all(|c| c.is_ascii_hexdigit())
            || !n.dynamic.is_empty()
        {
            return Err("Invalid private node/architecture/dynamic edge".into());
        }
    }
    let os: BTreeSet<_> = m.os.iter().collect();
    if os.len() != m.os.len() || m.os.iter().any(|n| !audited_os(n)) {
        return Err("Unreviewed OS classification".into());
    }
    let adapter = *names.get(&m.adapter).ok_or("Missing adapter node")?;
    let entry = m.nodes[adapter]
        .image
        .exports
        .get("kp_ffmpeg_get_api")
        .ok_or("Missing adapter entry export")?;
    if !entry.executable || entry.forward.is_some() {
        return Err("Adapter entry must be direct executable CODE".into());
    }
    let mut edges = vec![BTreeSet::new(); m.nodes.len()];
    for (i, n) in m.nodes.iter().enumerate() {
        for import in &n.image.imports {
            if let Some(&j) = names.get(&import.dll) {
                if !m.nodes[j].image.exports.contains_key(&import.symbol) {
                    return Err(format!(
                        "Unresolved private import {}!{}",
                        import.dll, import.symbol
                    ));
                }
                edges[i].insert(j);
            } else if !os.contains(&import.dll) {
                return Err(format!("Unaccounted import {}", import.dll));
            }
        }
        for ex in n.image.exports.values() {
            if let Some(f) = &ex.forward {
                let (dll, symbol) = f.rsplit_once('.').ok_or("Malformed forward")?;
                let dll = format!("{}.dll", dll.to_ascii_lowercase().trim_end_matches(".dll"));
                if let Some(&j) = names.get(&dll) {
                    if !m.nodes[j].image.exports.contains_key(symbol) {
                        return Err("Unresolved private forward".into());
                    }
                    edges[i].insert(j);
                } else if !os.contains(&dll) {
                    return Err("Unaccounted forward".into());
                }
            }
        }
    }
    fn visit(
        i: usize,
        edges: &[BTreeSet<usize>],
        seen: &mut [u8],
        out: &mut Vec<usize>,
    ) -> Result<(), String> {
        if seen[i] == 1 {
            return Err("Private module cycle".into());
        }
        if seen[i] == 2 {
            return Ok(());
        }
        seen[i] = 1;
        for &j in &edges[i] {
            visit(j, edges, seen, out)?;
        }
        seen[i] = 2;
        out.push(i);
        Ok(())
    }
    let mut order = Vec::new();
    let mut seen = vec![0; m.nodes.len()];
    visit(adapter, &edges, &mut seen, &mut order)?;
    if order.len() != m.nodes.len() {
        return Err("Disconnected private node".into());
    }
    Ok(order)
}

pub mod source_boundary;
pub mod image_storage;
#[cfg(feature="candidate-verification")]
pub mod candidate;

#[cfg(all(windows,feature="application-lifecycle"))]
pub mod lifecycle;

pub mod storage_policy;
