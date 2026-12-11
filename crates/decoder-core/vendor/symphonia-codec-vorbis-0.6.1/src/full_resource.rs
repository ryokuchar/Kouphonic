// Symphonia
// This Source Code Form is subject to the Mozilla Public License, v. 2.0.
//! Borrowed full setup plan and the actual original constructor ledger. Plans
//! have private fields. Accounting never grants carrier/source permission.
use crate::resource::{QuoteError, QuoteErrorKind, SetupBooks, SetupQuote};
use std::{
    alloc::Layout,
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use symphonia_core::{
    allocation::AllocationObserver,
    errors::{Error, Result},
};
type QResult<T> = std::result::Result<T, QuoteError>;
fn fail(kind: QuoteErrorKind, at: u64) -> QuoteError {
    QuoteError {
        kind,
        at_bit: at,
        required: 0,
        allowed: None,
    }
}
fn add(a: u64, b: u64) -> QResult<u64> {
    a.checked_add(b)
        .ok_or_else(|| fail(QuoteErrorKind::ArithmeticLimit, 0))
}
fn mul(a: u64, b: u64) -> QResult<u64> {
    a.checked_mul(b)
        .ok_or_else(|| fail(QuoteErrorKind::ArithmeticLimit, 0))
}

#[derive(Clone, Copy, Default, Debug)]
struct FloorPlan {
    kind: u8,
    x: u8,
}
#[derive(Clone, Copy, Default, Debug)]
struct MapPlan {
    couples: u16,
    submaps: u8,
}
#[derive(Clone, Copy, Default)]
struct ResidueSyntax {
    kind: u8,
    begin: u32,
    end: u32,
    partition: u32,
}
#[derive(Clone, Copy, Default)]
struct MappingSyntax {
    submaps: u8,
    mux: [u8; 8],
    residue: [u8; 16],
    blocks: u8,
}
#[derive(Clone, Copy, Debug)]
struct TailPlan {
    floors: u8,
    floor: [FloorPlan; 64],
    residues: u8,
    classes: [u8; 64],
    mappings: u8,
    map: [MapPlan; 64],
    modes: u8,
    class_cap: [u64; 64],
    type2_cap: [u64; 64],
}
impl Default for TailPlan {
    fn default() -> Self {
        Self {
            floors: 0,
            floor: [FloorPlan::default(); 64],
            residues: 0,
            classes: [0; 64],
            mappings: 0,
            map: [MapPlan::default(); 64],
            modes: 0,
            class_cap: [0; 64],
            type2_cap: [0; 64],
        }
    }
}
struct Bits<'a> {
    data: &'a [u8],
    at: u64,
    visits: u64,
    cancel: &'a AtomicBool,
}
impl Bits<'_> {
    fn get(&mut self, n: u32) -> QResult<u32> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(fail(QuoteErrorKind::Canceled, self.at));
        }
        if n > 32 || add(self.at, u64::from(n))? > self.data.len() as u64 * 8 {
            return Err(fail(QuoteErrorKind::InvalidExtent, self.at));
        }
        self.visits = add(self.visits, u64::from(n) + 1)?;
        let mut value = 0;
        for shift in 0..n {
            let bit = self.at + u64::from(shift);
            value |= u32::from((self.data[(bit / 8) as usize] >> (bit & 7)) & 1) << shift;
        }
        self.at += u64::from(n);
        Ok(value)
    }
    fn index(&mut self, n: u32, count: u32) -> QResult<u32> {
        let v = self.get(n)?;
        if v >= count {
            Err(fail(QuoteErrorKind::InvalidHeader, self.at))
        } else {
            Ok(v)
        }
    }
}
fn tail(
    setup: &[u8],
    book: SetupQuote,
    channels: u8,
    short: usize,
    long: usize,
    cancel: &AtomicBool,
) -> QResult<(TailPlan, u64)> {
    let mut r = Bits {
        data: setup,
        at: book.end_of_books_bit(),
        visits: 0,
        cancel,
    };
    let books = u32::from(book.books());
    let mut p = TailPlan::default();
    let transforms = r.get(6)? + 1;
    for _ in 0..transforms {
        if r.get(16)? != 0 {
            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
        }
    }
    p.floors = (r.get(6)? + 1) as u8;
    for i in 0..usize::from(p.floors) {
        match r.get(16)? {
            0 => {
                r.get(8)?;
                r.get(16)?;
                r.get(16)?;
                r.get(6)?;
                r.get(8)?;
                let n = r.get(4)? + 1;
                for _ in 0..n {
                    r.index(8, books)?;
                }
                p.floor[i] = FloorPlan { kind: 0, x: 0 };
            }
            1 => {
                let n = r.get(5)? as usize;
                let mut partitions = [0usize; 32];
                let mut dimensions = [0usize; 16];
                let mut high = 0;
                for slot in &mut partitions[..n] {
                    *slot = r.get(4)? as usize;
                    high = high.max(*slot);
                }
                if n > 0 {
                    for dim in &mut dimensions[..=high] {
                        *dim = r.get(3)? as usize + 1;
                        let sub = r.get(2)?;
                        if sub != 0 {
                            r.index(8, books)?;
                        }
                        for _ in 0..1u32 << sub {
                            let b = r.get(8)?;
                            if b > books {
                                return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
                            }
                        }
                    }
                }
                r.get(2)?;
                let range = r.get(4)?;
                let mut xs = [0u32; 65];
                xs[1] = 1u32 << range;
                let mut count = 2;
                for class in &partitions[..n] {
                    for _ in 0..dimensions[*class] {
                        if count == 65 {
                            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
                        }
                        let x = r.get(range)?;
                        r.visits = add(r.visits, count as u64)?;
                        if xs[..count].contains(&x) {
                            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
                        }
                        xs[count] = x;
                        count += 1;
                    }
                }
                p.floor[i] = FloorPlan {
                    kind: 1,
                    x: count as u8,
                };
            }
            _ => return Err(fail(QuoteErrorKind::InvalidHeader, r.at)),
        }
    }
    p.residues = (r.get(6)? + 1) as u8;
    let mut residues = [ResidueSyntax::default(); 64];
    for i in 0..usize::from(p.residues) {
        let kind = r.get(16)?;
        if kind > 2 {
            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
        }
        let begin = r.get(24)?;
        let end = r.get(24)?;
        if end < begin {
            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
        }
        let partition = r.get(24)? + 1;
        let classes = (r.get(6)? + 1) as usize;
        r.index(8, books)?;
        let mut cascades = [0u8; 64];
        for c in &mut cascades[..classes] {
            let low = r.get(3)?;
            let high = if r.get(1)? != 0 { r.get(5)? } else { 0 };
            *c = ((high << 3) | low) as u8;
        }
        for c in &cascades[..classes] {
            for bit in 0..8 {
                if c & (1 << bit) != 0 {
                    r.index(8, books)?;
                }
            }
        }
        p.classes[i] = classes as u8;
        residues[i] = ResidueSyntax {
            kind: kind as u8,
            begin,
            end,
            partition,
        };
    }
    p.mappings = (r.get(6)? + 1) as u8;
    let mut maps = [MappingSyntax::default(); 64];
    for (i, map) in maps[..usize::from(p.mappings)].iter_mut().enumerate() {
        if r.get(16)? != 0 {
            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
        }
        let sub = if r.get(1)? != 0 { r.get(4)? + 1 } else { 1 };
        let couples = if r.get(1)? != 0 { r.get(8)? + 1 } else { 0 };
        let width = 32 - u32::from(channels - 1).leading_zeros();
        for _ in 0..couples {
            let a = r.index(width, u32::from(channels))?;
            let b = r.index(width, u32::from(channels))?;
            if a == b {
                return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
            }
        }
        if r.get(2)? != 0 {
            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
        }
        let mut m = MappingSyntax {
            submaps: sub as u8,
            ..Default::default()
        };
        if sub > 1 {
            for v in &mut m.mux[..usize::from(channels)] {
                *v = r.index(4, sub)? as u8;
            }
        }
        for v in &mut m.residue[..sub as usize] {
            r.get(8)?;
            r.index(8, u32::from(p.floors))?;
            *v = r.index(8, u32::from(p.residues))? as u8;
        }
        p.map[i] = MapPlan {
            couples: couples as u16,
            submaps: sub as u8,
        };
        *map = m;
    }
    p.modes = (r.get(6)? + 1) as u8;
    for _ in 0..p.modes {
        let block = r.get(1)?;
        if r.get(16)? != 0 || r.get(16)? != 0 {
            return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
        }
        let map = r.index(8, u32::from(p.mappings))? as usize;
        maps[map].blocks |= 1 << block;
    }
    if r.get(1)? != 1 {
        return Err(fail(QuoteErrorKind::InvalidHeader, r.at));
    }
    // Participating channels are counted before packet do_not_decode exits.
    for m in &maps[..usize::from(p.mappings)] {
        for (bit, block) in [(1, short), (2, long)] {
            if m.blocks & bit == 0 {
                continue;
            }
            for sub in 0..m.submaps {
                let participating = m.mux[..usize::from(channels)]
                    .iter()
                    .filter(|v| **v == sub)
                    .count();
                let index = usize::from(m.residue[usize::from(sub)]);
                let syntax = residues[index];
                let full = if syntax.kind == 2 {
                    block / 2 * participating
                } else {
                    block / 2
                };
                let len = (syntax.end as usize).min(full) - (syntax.begin as usize).min(full);
                let parts = len / syntax.partition as usize;
                let classes = if syntax.kind == 2 {
                    parts
                } else {
                    parts * participating
                };
                p.class_cap[index] = p.class_cap[index].max(classes as u64);
                if syntax.kind == 2 {
                    p.type2_cap[index] = p.type2_cap[index].max(full as u64);
                }
                r.visits = add(r.visits, u64::from(channels) + 1)?;
            }
        }
    }
    Ok((p, r.visits))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Books,
    Floors,
    Residues,
    Mappings,
    Modes,
    Windows,
    Channels,
    ShortImdct,
    LongImdct,
    Params,
    Output,
    Box,
    Decode,
}
const PHASES: [Phase; 12] = [
    Phase::Books,
    Phase::Floors,
    Phase::Residues,
    Phase::Mappings,
    Phase::Modes,
    Phase::Windows,
    Phase::Channels,
    Phase::ShortImdct,
    Phase::LongImdct,
    Phase::Params,
    Phase::Output,
    Phase::Box,
];
#[derive(Clone, Copy, Debug)]
pub struct FullQuote {
    book: SetupQuote,
    tail: TailPlan,
    short: usize,
    long: usize,
    channels: usize,
    header: usize,
    retained: u64,
    constructor_peak: u64,
    owner_peak: u64,
    retained_bound: u64,
    prepare_work: u64,
    constructor_work: u64,
    process_mask: u32,
    process_cold: u64,
}
impl FullQuote {
    pub fn retained_constructor_bytes(self) -> u64 {
        self.retained
    }
    pub fn retained_owner_bound_bytes(self) -> u64 {
        self.retained_bound
    }
    pub fn constructor_peak_bytes(self) -> u64 {
        self.constructor_peak
    }
    pub fn owner_peak_bytes(self) -> u64 {
        self.owner_peak
    }
    pub fn preflight_work_visits(self) -> u64 {
        self.prepare_work
    }
    pub fn constructor_work_bound(self) -> u64 {
        self.constructor_work
    }
    pub fn process_fft_mask(self) -> u32 {
        self.process_mask
    }
    pub fn process_cold_bytes(self) -> u64 {
        self.process_cold
    }
    pub fn requested_budget_bytes(self) -> QResult<u64> {
        // Newly initialized process tables survive construction and every
        // later residue growth. They are additive to the whole owner peak,
        // rather than only to the initial retained constructor state.
        add(self.owner_peak, self.process_cold)
    }
    pub fn complete_codec_constructor(self) -> bool {
        true
    }
    pub fn books(self) -> SetupQuote {
        self.book
    }
    pub fn setup_bytes(self) -> usize {
        self.book.encoded_setup_bytes() as usize
    }
    /// Read-only ordered allocator facts. Phase0 is the separately exposed
    /// book ledger; phases1..11 cover every remaining constructor request.
    pub fn constructor_phase_name(phase: usize) -> Option<&'static str> {
        [
            "books",
            "floors",
            "residues",
            "mappings",
            "modes",
            "windows",
            "channels",
            "short-imdct",
            "long-imdct",
            "parameters",
            "output",
            "box",
        ]
        .get(phase)
        .copied()
    }
    pub fn constructor_allocation(self, phase: usize, index: usize) -> Option<(usize, usize)> {
        let phase = *PHASES.get(phase)?;
        self.expected(phase, index).map(|l| (l.size(), l.align()))
    }
    fn expected(self, phase: Phase, index: usize) -> Option<Layout> {
        let mut at = 0usize;
        let mut found = None;
        let mut emit = |l: Layout| {
            if l.size() != 0 {
                if at == index {
                    found = Some(l);
                }
                at += 1;
            }
        };
        let array = |n: usize, size: usize, align: usize| {
            Layout::from_size_align(n.checked_mul(size).expect("prevalidated layout"), align)
                .expect("type layout")
        };
        match phase {
            Phase::Floors => {
                emit(
                    Layout::array::<crate::floor::FloorNode>(usize::from(self.tail.floors))
                        .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
                );
                for p in &self.tail.floor[..usize::from(self.tail.floors)] {
                    if p.kind == 0 {
                        emit(array(self.short / 2, 4, 4));
                        emit(array(self.long / 2, 4, 4));
                        emit(Layout::new::<crate::floor::Floor0>());
                    } else {
                        let n = usize::from(p.x);
                        emit(array(n, 4, 4));
                        emit(
                            Layout::array::<(usize, usize)>(n).expect(
                                "private plan bounds: counts<=256, blocks<=8192, channels<=8",
                            ),
                        );
                        emit(array(n, 1, 1));
                        emit(array(n, 4, 4));
                        emit(array(n, 4, 4));
                        emit(array(n, 1, 1));
                        emit(Layout::new::<crate::floor::Floor1>());
                    }
                }
            }
            Phase::Residues => {
                emit(
                    Layout::array::<crate::residue::Residue>(usize::from(self.tail.residues))
                        .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
                );
                for n in &self.tail.classes[..usize::from(self.tail.residues)] {
                    emit(crate::residue::class_layout(usize::from(*n)));
                }
            }
            Phase::Mappings => {
                emit(
                    Layout::array::<crate::Mapping>(usize::from(self.tail.mappings))
                        .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
                );
                for m in &self.tail.map[..usize::from(self.tail.mappings)] {
                    emit(
                        Layout::array::<crate::ChannelCouple>(usize::from(m.couples))
                            .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
                    );
                    emit(array(self.channels, 1, 1));
                    emit(
                        Layout::array::<crate::SubMap>(usize::from(m.submaps))
                            .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
                    );
                }
            }
            Phase::Modes => emit(
                Layout::array::<crate::Mode>(usize::from(self.tail.modes))
                    .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
            ),
            Phase::Windows => {
                emit(array(self.short / 2, 4, 4));
                emit(array(self.long / 2, 4, 4));
            }
            Phase::Channels => {
                emit(
                    Layout::array::<crate::dsp::DspChannel>(self.channels)
                        .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
                );
                for _ in 0..self.channels {
                    for n in [self.long / 2, self.long / 2, self.long, self.long / 2] {
                        emit(array(n, 4, 4));
                    }
                }
            }
            Phase::ShortImdct | Phase::LongImdct => {
                let n = if phase == Phase::ShortImdct {
                    self.short
                } else {
                    self.long
                };
                emit(array(n / 4, 8, 4));
                emit(array(n / 4, 8, 4));
                emit(array(n / 4, 2, 2));
            }
            Phase::Params => emit(array(self.header, 1, 1)),
            Phase::Output => {
                if self.channels > 3 {
                    emit(
                        Layout::array::<Vec<f32>>(self.channels)
                            .expect("private plan bounds: counts<=256, blocks<=8192, channels<=8"),
                    );
                }
                for _ in 0..self.channels {
                    emit(array(self.long, 4, 4));
                }
            }
            Phase::Box => emit(Layout::new::<crate::VorbisDecoder>()),
            Phase::Books | Phase::Decode => {}
        }
        found
    }
}

/// Cannot be made from public counts: owns only borrows of the original params
/// and exact setup bytes that were just validated without any input-sized heap.
pub struct Prepared<'a> {
    pub(crate) params: &'a symphonia_core::codecs::audio::AudioCodecParameters,
    pub(crate) ident: crate::IdentHeader,
    pub(crate) setup: &'a [u8],
    quote: FullQuote,
}
impl Prepared<'_> {
    pub fn quote(&self) -> FullQuote {
        self.quote
    }
}
pub fn prepare<'a>(
    params: &'a symphonia_core::codecs::audio::AudioCodecParameters,
    cancel: &AtomicBool,
) -> QResult<Prepared<'a>> {
    use symphonia_core::io::BufReader;
    if params.codec != symphonia_core::codecs::audio::well_known::CODEC_ID_VORBIS {
        return Err(fail(QuoteErrorKind::InvalidHeader, 0));
    }
    let extra = params
        .extra_data
        .as_deref()
        .ok_or_else(|| fail(QuoteErrorKind::InvalidHeader, 0))?;
    if cancel.load(Ordering::Acquire) {
        return Err(fail(QuoteErrorKind::Canceled, 0));
    }
    let (ident, setup) = if extra.first() == Some(&crate::XIPH_LACED_LEADING_HEADER) {
        let (i, s) = crate::unpack_xiph_laced_extradata(extra)
            .map_err(|_| fail(QuoteErrorKind::InvalidHeader, 0))?;
        (
            crate::read_ident_header(&mut BufReader::new(i))
                .map_err(|_| fail(QuoteErrorKind::InvalidHeader, 0))?,
            s,
        )
    } else {
        let mut r = BufReader::new(extra);
        let i =
            crate::read_ident_header(&mut r).map_err(|_| fail(QuoteErrorKind::InvalidHeader, 0))?;
        (i, r.read_buf_bytes_available_ref())
    };
    if !(1..=8).contains(&ident.n_channels) {
        return Err(fail(QuoteErrorKind::InvalidHeader, 0));
    }
    if matches!(
        params.channels,
        Some(symphonia_core::audio::Channels::Custom(_))
    ) {
        return Err(fail(QuoteErrorKind::InvalidHeader, 0));
    }
    let book = SetupBooks::quote(setup, || cancel.load(Ordering::Acquire))?;
    let short = 1usize << ident.bs0_exp;
    let long = 1usize << ident.bs1_exp;
    let (plan, visits) = tail(setup, book, ident.n_channels, short, long, cancel)?;
    let mut mask = 0;
    let mut size = 64;
    while size <= long / 4 {
        mask |= 1 << size.trailing_zeros();
        size *= 2;
    }
    let initialized = symphonia_core::dsp::fft::initialized_fft_tables();
    let mut q = FullQuote {
        book,
        tail: plan,
        short,
        long,
        channels: usize::from(ident.n_channels),
        header: extra.len(),
        retained: book.retained_backing_bytes(),
        constructor_peak: book.peak_backing_bytes(),
        owner_peak: 0,
        retained_bound: 0,
        prepare_work: add(mul(book.parse_work().total_visits()?, 1)?, visits)?,
        constructor_work: 0,
        process_mask: mask,
        process_cold: symphonia_core::dsp::fft::fft_table_bytes(mask & !initialized),
    };
    let mut requests = 0;
    for phase in PHASES.into_iter().skip(1) {
        let mut index = 0;
        while let Some(l) = q.expected(phase, index) {
            q.retained = add(q.retained, l.size() as u64)?;
            index += 1;
            requests += 1;
        }
        q.constructor_peak = q.constructor_peak.max(q.retained);
    }
    let mut scratch = 0;
    let mut largest = 0;
    for i in 0..usize::from(plan.residues) {
        let a = plan.class_cap[i];
        let b = mul(plan.type2_cap[i], 4)?;
        scratch = add(scratch, add(a, b)?)?;
        largest = largest.max(a.max(b));
    }
    q.retained_bound = add(q.retained, scratch)?;
    q.owner_peak = q.constructor_peak.max(add(q.retained_bound, largest)?);
    // Actual instrumented visits plus finite source-derived bounds for bit
    // rereads, X neighbor/sort visits, initializations and transform tables.
    q.constructor_work = add(
        book.construction_work_upper(),
        add(
            mul(book.parse_work().total_visits()?, 4)?,
            add(
                mul(visits, 2)?,
                add(
                    mul(requests, 512)?,
                    add(
                        mul((short + long) as u64, 8)?,
                        mul((long * q.channels) as u64, 8)?,
                    )?,
                )?,
            )?,
        )?,
    )?;
    // The encoded parameter clone is a distinct original backing. In the
    // accepted Xiph-laced form it may also contain a comment header, so charge
    // its actual extent separately from setup parsing visits.
    q.constructor_work = add(q.constructor_work, extra.len() as u64)?;
    Ok(Prepared {
        params,
        ident,
        setup,
        quote: q,
    })
}

#[derive(Clone, Copy, Debug)]
pub enum Budget {
    DynamicExistingFences,
    RequestedBytes(u64),
}
#[derive(Clone, Copy, Debug)]
pub struct Receipt {
    pub quote: FullQuote,
    pub actual_constructor_peak: u64,
    pub actual_constructor_retained: u64,
    pub constructor_requests: u64,
    pub constructor_work: u64,
    pub process_new_bytes: u64,
    pub owner_id: u64,
}
#[derive(Clone)]
pub(crate) struct Runtime {
    pub quote: FullQuote,
    pub live: u64,
    pub peak: u64,
    pub requests: u64,
    pub work: u64,
    pub process_new: u64,
    pub owner_id: u64,
    pub cancel: Arc<AtomicBool>,
}
impl Runtime {
    pub(crate) fn receipt(&self) -> Receipt {
        Receipt {
            quote: self.quote,
            actual_constructor_peak: self.peak,
            actual_constructor_retained: self.live,
            constructor_requests: self.requests,
            constructor_work: self.work,
            process_new_bytes: self.process_new,
            owner_id: self.owner_id,
        }
    }
    pub(crate) fn packet_work_bound(&self, bytes: usize) -> QResult<u64> {
        let bit_visits = mul(bytes as u64, 128)?;
        let transform_and_floor = mul((self.quote.long * self.quote.channels) as u64, 128)?;
        add(self.work, add(bit_visits, add(transform_and_floor, 1024)?)?)
    }
}
struct Active {
    runtime: Runtime,
    phase: Phase,
    index: usize,
    work_limit: u64,
    growth: Option<Layout>,
}
thread_local! {static ACTIVE:RefCell<Option<Active>>=const{RefCell::new(None)};static LAST:RefCell<Option<(u64,QuoteError)>>=const{RefCell::new(None)};}
static NEXT: AtomicU64 = AtomicU64::new(1);
pub fn take_failure(owner_id: u64) -> Option<QuoteError> {
    LAST.with(|s| {
        let mut s = s.borrow_mut();
        if s.as_ref().is_some_and(|v| v.0 == owner_id) {
            s.take().map(|v| v.1)
        } else {
            None
        }
    })
}
pub(crate) fn current_failure() -> Option<QuoteError> {
    let id = ACTIVE.with(|s| s.borrow().as_ref().map(|a| a.runtime.owner_id));
    LAST.with(|s| s.borrow().as_ref().filter(|v| Some(v.0) == id).map(|v| v.1))
}
pub(crate) fn bridge_quote_error(q: QuoteError) -> Error {
    ACTIVE.with(|s| match s.borrow().as_ref() {
        Some(a) => record_error(a, q),
        None => Error::LimitError("vorbis construction resource"),
    })
}
pub(crate) fn allocation_failure(l: Layout) -> Error {
    bridge_quote_error(QuoteError {
        kind: QuoteErrorKind::AllocationFailure,
        at_bit: 0,
        required: l.size() as u64,
        allowed: None,
    })
}
pub(crate) fn source_work(n: u64) -> QResult<()> {
    work(n).map_err(|_| {
        current_failure().unwrap_or_else(|| fail(QuoteErrorKind::ConstructionMismatch, 0))
    })
}
pub(crate) fn source_request(l: Layout) -> QResult<()> {
    request(l).map_err(|_| {
        current_failure().unwrap_or_else(|| fail(QuoteErrorKind::ConstructionMismatch, 0))
    })
}
pub(crate) fn source_release(n: u64) -> QResult<()> {
    release(n).map_err(|_| {
        current_failure().unwrap_or_else(|| fail(QuoteErrorKind::ConstructionMismatch, 0))
    })
}
pub(crate) fn source_book_done(n: u64) -> QResult<()> {
    after_book_drop(n).map_err(|_| {
        current_failure().unwrap_or_else(|| fail(QuoteErrorKind::ConstructionMismatch, 0))
    })
}
fn record_error(a: &Active, e: QuoteError) -> Error {
    LAST.with(|s| *s.borrow_mut() = Some((a.runtime.owner_id, e)));
    match e.kind {
        QuoteErrorKind::InvalidHeader
        | QuoteErrorKind::InvalidExtent
        | QuoteErrorKind::InvalidLookup
        | QuoteErrorKind::InvalidTree
        | QuoteErrorKind::InvalidOrderedRun => Error::DecodeError("vorbis admitted grammar"),
        _ => Error::LimitError("vorbis admitted resource/cancellation"),
    }
}
fn checked<T>(f: impl FnOnce(&mut Active) -> QResult<T>) -> Result<Option<T>> {
    ACTIVE.with(|s| {
        let mut state = s.borrow_mut();
        let Some(a) = state.as_mut() else {
            return Ok(None);
        };
        if a.runtime.cancel.load(Ordering::Acquire) {
            return Err(record_error(a, fail(QuoteErrorKind::Canceled, 0)));
        }
        f(a).map(Some).map_err(|e| record_error(a, e))
    })
}
pub(crate) struct Scope;
impl Scope {
    pub(crate) fn constructor(
        p: &Prepared<'_>,
        cancel: Arc<AtomicBool>,
        budget: Budget,
    ) -> QResult<Self> {
        let q = p.quote;
        let required = q.requested_budget_bytes()?;
        if let Budget::RequestedBytes(allowed) = budget {
            if required > allowed {
                return Err(QuoteError {
                    kind: QuoteErrorKind::RequestedByteLimit,
                    at_bit: 0,
                    required,
                    allowed: Some(allowed),
                });
            }
        }
        // Keep the pinned crate's Rust1.85 source compatibility. The equivalent
        // try_update name was introduced only in Rust1.95.
        #[allow(deprecated)]
        let id = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| fail(QuoteErrorKind::ArithmeticLimit, 0))?;
        let runtime = Runtime {
            quote: q,
            live: 0,
            peak: 0,
            requests: 0,
            work: 0,
            process_new: 0,
            owner_id: id,
            cancel,
        };
        Self::enter(runtime, Phase::Books, q.constructor_work)
    }
    pub(crate) fn packet(runtime: Runtime, limit: u64) -> QResult<Self> {
        Self::enter(runtime, Phase::Decode, limit)
    }
    fn enter(runtime: Runtime, phase: Phase, work_limit: u64) -> QResult<Self> {
        ACTIVE.with(|s| {
            let mut state = s.borrow_mut();
            if state.is_some() {
                return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
            }
            *state = Some(Active {
                runtime,
                phase,
                index: 0,
                work_limit,
                growth: None,
            });
            Ok(Self)
        })
    }
    pub(crate) fn finish(self) -> Runtime {
        let r = ACTIVE.with(|s| {
            s.borrow_mut()
                .take()
                .expect("original resource scope")
                .runtime
        });
        std::mem::forget(self);
        r
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.with(|s| {
            s.borrow_mut().take();
        });
    }
}
pub(crate) fn phase(phase: Phase) -> Result<()> {
    checked(|a| {
        if !matches!(a.phase, Phase::Books | Phase::Decode)
            && a.runtime.quote.expected(a.phase, a.index).is_some()
        {
            return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
        }
        a.phase = phase;
        a.index = 0;
        Ok(())
    })?;
    Ok(())
}
pub(crate) fn complete_constructor() -> Result<()> {
    checked(|a| {
        if a.phase != Phase::Box
            || a.runtime.quote.expected(a.phase, a.index).is_some()
            || a.runtime.live != a.runtime.quote.retained
        {
            return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
        }
        Ok(())
    })?;
    Ok(())
}
pub(crate) fn request(layout: Layout) -> Result<()> {
    if layout.size() == 0 {
        return Ok(());
    }
    checked(|a| {
        if a.phase == Phase::Decode {
            if a.growth.take() != Some(layout) {
                return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
            }
        } else if a.phase != Phase::Books {
            if a.runtime.quote.expected(a.phase, a.index) != Some(layout) {
                return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
            }
            a.index += 1;
        }
        let next = add(a.runtime.live, layout.size() as u64)?;
        let allowed = if a.phase == Phase::Books {
            a.runtime.quote.book.peak_backing_bytes()
        } else if a.phase == Phase::Decode {
            a.runtime.quote.owner_peak
        } else {
            a.runtime.quote.constructor_peak
        };
        if next > allowed {
            return Err(QuoteError {
                kind: QuoteErrorKind::RequestedByteLimit,
                at_bit: 0,
                required: next,
                allowed: Some(allowed),
            });
        }
        a.runtime.live = next;
        a.runtime.peak = a.runtime.peak.max(next);
        a.runtime.requests = add(a.runtime.requests, 1)?;
        Ok(())
    })?;
    Ok(())
}
pub(crate) fn release(bytes: u64) -> Result<()> {
    checked(|a| {
        a.runtime.live = a
            .runtime
            .live
            .checked_sub(bytes)
            .ok_or_else(|| fail(QuoteErrorKind::ConstructionMismatch, 0))?;
        Ok(())
    })?;
    Ok(())
}
pub(crate) fn live() -> u64 {
    ACTIVE.with(|s| s.borrow().as_ref().map_or(0, |a| a.runtime.live))
}
pub(crate) fn after_book_drop(target: u64) -> Result<()> {
    checked(|a| {
        if target > a.runtime.live {
            return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
        }
        a.runtime.live = target;
        Ok(())
    })?;
    Ok(())
}
pub(crate) fn work(visits: u64) -> Result<()> {
    checked(|a| {
        let n = add(a.runtime.work, visits)?;
        if n > a.work_limit {
            return Err(QuoteError {
                kind: QuoteErrorKind::WorkLimit,
                at_bit: 0,
                required: n,
                allowed: Some(a.work_limit),
            });
        }
        a.runtime.work = n;
        Ok(())
    })?;
    Ok(())
}
pub(crate) fn vector<T>(n: usize) -> Result<Vec<T>> {
    symphonia_core::allocation::vector(n, &mut Current)
}
pub(crate) fn filled<T: Copy>(n: usize, v: T) -> Result<Vec<T>> {
    symphonia_core::allocation::filled(n, v, &mut Current)
}
pub(crate) fn held<T>(v: T) -> Result<Vec<T>> {
    let mut out = vector(1)?;
    out.push(v);
    Ok(out)
}
pub(crate) struct Current;
impl AllocationObserver for Current {
    fn request(&mut self, l: Layout) -> Result<()> {
        request(l)
    }
    fn work(&mut self, n: u64) -> Result<()> {
        work(n)
    }
    fn allocation_failure(&mut self, l: Layout) -> Error {
        allocation_failure(l)
    }
}
pub(crate) struct Process;
impl AllocationObserver for Process {
    fn request(&mut self, l: Layout) -> Result<()> {
        checked(|a| {
            let n = add(a.runtime.process_new, l.size() as u64)?;
            if n > a.runtime.quote.process_cold {
                return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
            }
            a.runtime.process_new = n;
            Ok(())
        })?;
        Ok(())
    }
    fn work(&mut self, n: u64) -> Result<()> {
        work(n)
    }
    fn allocation_failure(&mut self, l: Layout) -> Error {
        allocation_failure(l)
    }
}
pub(crate) fn grow<T: Copy>(
    v: &mut Vec<T>,
    len: usize,
    value: T,
    index: usize,
    type2: bool,
) -> Result<()> {
    checked(|a| {
        if index >= usize::from(a.runtime.quote.tail.residues) {
            return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
        }
        let cap = if type2 {
            a.runtime.quote.tail.type2_cap[index]
        } else {
            a.runtime.quote.tail.class_cap[index]
        };
        if len as u64 > cap {
            return Err(fail(QuoteErrorKind::ConstructionMismatch, 0));
        }
        Ok(())
    })?;
    if len > v.capacity() {
        let old = Layout::array::<T>(v.capacity())
            .map_err(|_| Error::LimitError("residue old extent"))?;
        let new = Layout::array::<T>(len).map_err(|_| Error::LimitError("residue extent"))?;
        checked(|a| {
            a.growth = Some(new);
            Ok(())
        })?;
        request(new)?;
        v.try_reserve_exact(len - v.len())
            .map_err(|_| allocation_failure(new))?;
        if v.capacity() != len {
            return Err(Error::LimitError("residue capacity"));
        }
        release(old.size() as u64)?;
    }
    while v.len() < len {
        let end = (v.len() + 256).min(len);
        work((end - v.len()) as u64)?;
        v.resize(end, value);
    }
    Ok(())
}
/// Per participating thread; static/TLS controls, not allocator bookkeeping,
/// caller stack or a process-global owner-count assumption.
pub fn thread_control_bytes() -> (usize, usize) {
    (
        std::mem::size_of::<RefCell<Option<Active>>>(),
        std::mem::size_of::<RefCell<Option<(u64, QuoteError)>>>(),
    )
}
