//! Read-only test observations of original settings-writer ownership/stack.
use super::*;
use serde_json::{Value, json};

struct WriterRecords {
    rows: Vec<Value>,
    joined: Option<bool>,
}
pub(crate) struct WriterObservation {
    thread: std::thread::ThreadId,
    records: Mutex<WriterRecords>,
}
static OBSERVED_WRITER: Mutex<Option<std::sync::Weak<WriterObservation>>> = Mutex::new(None);

fn observation_for(thread: std::thread::ThreadId) -> Option<Arc<WriterObservation>> {
    OBSERVED_WRITER
        .lock()
        .unwrap()
        .as_ref()
        .and_then(std::sync::Weak::upgrade)
        .filter(|observation| observation.thread == thread)
}
pub(super) fn document(label: &str, d: &crate::eq_contract::EqDocument) -> Value {
    let profiles = d.profiles.as_slice();
    let bytes = d.profiles.retained_capacity()
        * std::mem::size_of::<crate::eq_contract::EqProfile>()
        + profiles
            .iter()
            .map(|p| {
                p.points.retained_capacity() * std::mem::size_of::<crate::eq_contract::EqPoint>()
                    + p.name.retained_capacity()
            })
            .sum::<usize>();
    json!({"label":label,"revision":d.revision.get(),"document_address":format!("{d:p}"),"profiles_address":format!("{:p}",profiles.as_ptr()),"profiles_len":profiles.len(),"profiles_capacity":d.profiles.retained_capacity(),"document_inline_bytes":std::mem::size_of::<crate::eq_contract::EqDocument>(),"owned_buffer_request_bytes":bytes,"profiles":profiles.iter().map(|p|json!({"id":p.id.get(),"points_address":format!("{:p}",p.points.as_slice().as_ptr()),"points_len":p.points.as_slice().len(),"points_capacity":p.points.retained_capacity(),"name_address":format!("{:p}",p.name.as_str().as_ptr()),"name_bytes":p.name.as_str().len(),"name_capacity":p.name.retained_capacity()})).collect::<Vec<_>>(),"qualification":"Actual owned capacities; excludes allocator rounding/bookkeeping and Arc allocation headers. Do not sum aliases or different phases."})
}
pub(super) fn observe(phase: &str, attempt: &WriteAttempt) {
    let thread = std::thread::current();
    let Some(observation) = observation_for(thread.id()) else {
        return;
    };
    assert_eq!(thread.name(), Some("settings-writer"));
    let stack = stack();
    let previous = attempt.previous.lock().unwrap();
    let previous = match &*previous {
        PreviousSettings::Known(basis) => json!({
            "semantic": basis.previous.semantic.as_ref().map(|settings| document("actual_previous_readback", &settings.eq)),
            "raw_previous_capacity": match &basis.previous.raw_basis { settings::RawSettingsBasis::Absent => 0, settings::RawSettingsBasis::Present(raw) => raw.capacity() },
            "aggregate_raw_capacity": basis.raw_capacity(),
            "aggregate_raw_reservation": settings::SETTINGS_RAW_CAPACITY_RESERVATION,
            "unchanged_original": basis.unchanged_original(),
            "replacement_acknowledged": basis.replacement_acknowledged(),
            "byte_evidence": format!("{:?}", basis.byte_evidence),
        }),
        PreviousSettings::Unknown => json!("unknown"),
    };
    let row = json!({"phase":phase,"attempt":attempt.owner.id(),"worker":format!("{:?}",thread.id()),"document":document("actual_worker_settings",&attempt.settings.eq),"previous":previous,"candidate_raw_capacity":attempt.candidate_bytes.capacity(),"candidate_raw_address":format!("{:p}",Arc::as_ptr(&attempt.candidate_bytes)),"aggregate_raw_reservation":settings::SETTINGS_RAW_CAPACITY_RESERVATION,"stack":stack});
    let mut records = observation.records.lock().unwrap();
    let rows = &mut records.rows;
    assert!(rows.len() < 12);
    rows.push(row);
}
pub(super) fn joined(id: std::thread::ThreadId, ok: bool) {
    if let Some(observation) = observation_for(id) {
        // SettingsWriter still reports its real shutdown failure. The
        // qualification checks the original observed thread's join separately.
        observation.records.lock().unwrap_or_else(|e| e.into_inner()).joined = Some(ok);
    }
}
impl Owner {
    pub(crate) fn eq_resource_writer_begin(&mut self) -> Arc<WriterObservation> {
        self.ensure_settings_writer().unwrap();
        let writer = self.settings_writer.writer.as_ref().unwrap();
        assert!(writer.inflight.is_none());
        let observation = Arc::new(WriterObservation {
            thread: writer.owner.as_ref().unwrap().thread().id(),
            records: Mutex::new(WriterRecords { rows: Vec::with_capacity(12), joined: None }),
        });
        let mut active = OBSERVED_WRITER.lock().unwrap();
        assert!(active.as_ref().and_then(std::sync::Weak::upgrade).is_none());
        *active = Some(Arc::downgrade(&observation));
        observation
    }
    pub(crate) fn eq_resource_document(label: &str, d: &crate::eq_contract::EqDocument) -> Value {
        document(label, d)
    }
    pub(crate) fn eq_resource_writer_snapshot(&self) -> Value {
        let writer = self.settings_writer.writer.as_ref().unwrap();
        let inflight = writer.inflight.as_ref().unwrap();
        json!({"metadata_saved":document("metadata_saved",&self.settings_writer.eq_saved),"writer_inflight":document("actual_inflight_settings",&inflight.settings.eq),"inflight_attempt":inflight.owner.id(),"previous_control_address":format!("{:p}",Arc::as_ptr(&inflight.previous))})
    }
}
impl WriterObservation {
    pub(crate) fn report(&self) -> Value {
        let records = self.records.lock().unwrap();
        assert!(!records.rows.is_empty());
        assert_eq!(records.joined, Some(true));
        json!({"records":&records.rows,"original_settings_writer_joined":true,"observer_record_cap":12,"observer_allocations_excluded_from_logical_product_bytes":true,"fixed_inline_layouts":{"settings":std::mem::size_of::<Settings>(),"write_attempt":std::mem::size_of::<WriteAttempt>(),"write_request":std::mem::size_of::<WriteRequest>(),"write_result":std::mem::size_of::<WriteResult>(),"writer":std::mem::size_of::<Writer>(),"previous_settings":std::mem::size_of::<PreviousSettings>(),"raw_bytes":std::mem::size_of::<settings::RawBytes>(),"settings_document_basis":std::mem::size_of::<settings::SettingsDocumentBasis>(),"aggregate_raw_capacity_reservation":settings::SETTINGS_RAW_CAPACITY_RESERVATION,"profile":std::mem::size_of::<crate::eq_contract::EqProfile>(),"point":std::mem::size_of::<crate::eq_contract::EqPoint>(),"header_gain_facts":std::mem::size_of::<crate::eq_contract::HeaderGainFacts>(),"captured_loudness":std::mem::size_of::<crate::eq_contract::CapturedLoudness>(),"source_version":std::mem::size_of::<crate::eq_contract::SourceVersion>(),"dsp_key":std::mem::size_of::<crate::eq_contract::DspKey>()},"arc_requested_layouts":{"settings":arc_layout::<Settings>(),"document":arc_layout::<crate::eq_contract::EqDocument>(),"profile":arc_layout::<crate::eq_contract::EqProfile>(),"header":arc_layout::<crate::eq_contract::HeaderGainFacts>(),"capture":arc_layout::<crate::eq_contract::CapturedLoudness>(),"previous_control":arc_layout::<Mutex<PreviousSettings>>(),"raw_bytes":arc_layout::<settings::RawBytes>()},"layout_meaning":"Static inline/requested layout on the pinned Rust toolchain. Arc prefix follows the pinned repr(C) ArcInner implementation, not a portable API. Buffers and allocator residency are separate; inline EqDocument is already part of the shared Settings allocation; attempt handles alias it."})
    }
}
fn arc_layout<T>() -> Value {
    let prefix = std::alloc::Layout::new::<[std::sync::atomic::AtomicUsize; 2]>();
    let (layout, offset) = prefix.extend(std::alloc::Layout::new::<T>()).unwrap();
    let layout = layout.pad_to_align();
    json!({"payload_inline":std::mem::size_of::<T>(),"control_and_padding_prefix":offset,"allocation_request_bytes":layout.size(),"alignment":layout.align()})
}
#[repr(C)]
struct MemoryInfo {
    base: *mut std::ffi::c_void,
    allocation_base: *mut std::ffi::c_void,
    allocation_protect: u32,
    partition: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
    fn VirtualQuery(
        address: *const std::ffi::c_void,
        information: *mut MemoryInfo,
        length: usize,
    ) -> usize;
}
fn query(address: usize) -> MemoryInfo {
    let mut info = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
    // SAFETY: Same pinned x64 MEMORY_BASIC_INFORMATION layout/read-only protocol
    // as eq_i_accounting; the queried address is not dereferenced.
    let n = unsafe {
        VirtualQuery(
            address as *const _,
            info.as_mut_ptr(),
            std::mem::size_of::<MemoryInfo>(),
        )
    };
    assert_eq!(n, std::mem::size_of::<MemoryInfo>());
    unsafe { info.assume_init() }
}
fn stack() -> Value {
    let (mut low, mut high) = (0, 0);
    // SAFETY: Original calling worker's Windows stack limits, into two locals.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    let marker = 0usize;
    let base = query(&marker as *const _ as usize).allocation_base as usize;
    let (mut at, mut committed, mut guard, mut regions) = (base, 0, 0, 0);
    while at < high {
        let q = query(at);
        assert_eq!(q.allocation_base as usize, base);
        let end = (q.base as usize + q.region_size).min(high);
        assert!(end > at);
        if q.state == 0x1000 {
            committed += end - at;
            if q.protect & 0x100 != 0 {
                guard += end - at
            }
        }
        regions += 1;
        assert!(regions < 16);
        at = end;
    }
    json!({"reserved_bytes":high-base,"committed_bytes":committed,"guard_bytes_included_in_commit":guard,"regions":regions,"meaning":"Original calling writer, after actual work; page-granular extent including observer frames, not exact deepest written byte"})
}
