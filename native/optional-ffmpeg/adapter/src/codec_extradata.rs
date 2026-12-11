//! GPL-3.0-only. One selected CodecRoot parameters-to-context extradata copy.
//! Native probes, parameters copies and other property backing are separate.
use crate::{
    backing::{Counts, Ledger, Owner},
    decode::Fault,
    opus_pool::Ticket,
};
use ffmpeg_sys_next as sys;
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
pub const REQUEST_MAX: usize = 255 * 255 + 64;
const PRIOR: u32 = 256;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Copies {
    pub ticket: Ticket,
    pub nonce: u64,
    pub format: usize,
    pub codec: usize,
    pub creates: u64,
    pub frees: u64,
    pub pending_frees: u64,
}
impl Copies {
    pub const ZERO: Self = Self {
        ticket: Ticket::ZERO,
        nonce: 0,
        format: 0,
        codec: 0,
        creates: 0,
        frees: 0,
        pending_frees: 0,
    };
    pub fn retired(self) -> bool {
        self.ticket.counts.retired()
    }
    pub fn counts(self) -> (usize, usize, usize) {
        let c = self.ticket.counts;
        (c.bytes, c.count, c.pending)
    }
}
#[derive(Clone, Copy)]
pub struct Binding {
    pub generation: u64,
    pub nonce: u64,
    pub format: usize,
    pub codec: usize,
}
fn current(c: &Counts, b: Binding) -> bool {
    c.generation == b.generation
        && c.packet.current_nonce == b.nonce
        && b.codec != 0
        && c.codec.bytes == 864
        && c.codec.count == 1
        && c.codec.pending == 0
        && c.packet
            .rows
            .iter()
            .any(|r| r.nonce == b.nonce && r.parent == b.format && r.phase == 1)
}
fn matching(c: &Counts, b: Binding) -> bool {
    let x = c.codec_extradata;
    x.nonce == b.nonce && x.format == b.format && x.codec == b.codec
}
fn fail(c: &mut Counts, what: &'static str, cleanup: bool) -> u32 {
    let e = Fault::new(
        POISONED,
        match what {
            "commit" => "Codec extradata commit invariant",
            "rollback" => "Codec extradata rollback invariant",
            "credit" => "Codec extradata credit invariant",
            "panic" => "Codec extradata callback panic",
            "pointer" => "Codec extradata original pointer invariant",
            _ => "Codec extradata original ticket invariant",
        },
    );
    c.faulted = true;
    if cleanup {
        c.packet.retirement.get_or_insert(e);
        c.first_codec_retirement.get_or_insert(e);
    } else {
        c.packet.primary.get_or_insert(e);
    }
    POISONED
}
fn binding(x: Copies, generation: u64) -> Binding {
    Binding {
        generation,
        nonce: x.nonce,
        format: x.format,
        codec: x.codec,
    }
}
/// The original current-binding guard covers mutation and panic recording alike.
pub fn event(l: &Ledger, b: Binding, raw: u32, p: usize, bytes: usize) -> u32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, b, raw, p, bytes)
    })) {
        Ok(v) => v,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !current(&c, b) {
                return POISONED;
            }
            fail(&mut c, "panic", raw & 255 >= 4 || raw & PRIOR != 0)
        }
    }
}
fn process(l: &Ledger, b: Binding, raw: u32, p: usize, bytes: usize) -> u32 {
    let a = raw & 255;
    let prior = raw & PRIOR != 0;
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !current(&c, b) {
            return POISONED;
        }
        if raw & !(PRIOR | 255) != 0
            || !matches!(a, 2 | 3 | 4 | 5 | 6)
            || (prior && !matches!(a, 3 | 5))
        {
            return fail(&mut c, "ticket", a >= 4 || prior);
        }
        if !(64..=REQUEST_MAX).contains(&bytes) {
            return fail(&mut c, "ticket", a >= 4 || prior);
        }
        if a == 2 {
            if c.faulted {
                return c
                    .packet
                    .primary
                    .or(c.packet.retirement)
                    .map_or(POISONED, |e| e.status);
            }
            #[cfg(test)]
            let refused = REFUSE_RESERVE.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refused = false;
            if refused || !c.codec_extradata.retired() {
                c.packet
                    .primary
                    .get_or_insert(Fault::new(LIMIT, "Codec extradata grant"));
                return LIMIT;
            }
            c.codec_extradata = Copies {
                ticket: Ticket::reserve(bytes),
                nonce: b.nonce,
                format: b.format,
                codec: b.codec,
                ..c.codec_extradata
            };
        } else {
            let x = c.codec_extradata;
            if !matching(&c, b)
                || x.ticket.counts.bytes != bytes
                || match a {
                    3 => x.ticket.status != 1 || p == 0,
                    4 => x.ticket.status != 1,
                    5 => {
                        !(x.ticket.status == 1 || x.ticket.status == 2 && c.faulted)
                            || x.ticket.pointer != p
                    }
                    _ => x.ticket.status != 2 || x.ticket.pointer != p,
                }
            {
                return fail(&mut c, "ticket", a >= 4 || prior);
            }
        }
    }
    #[cfg(test)]
    match a {
        2 => hook(&BEFORE_ALLOC),
        4 => hook(&AFTER_NULL),
        5 => hook(&AFTER_PENDING_FREE),
        6 => hook(&AFTER_FREE),
        _ => {}
    }
    #[cfg(feature = "backend-verification")]
    let refused = a == 6 && crate::s1a_verification::after_codec_extradata_free(b.generation);
    #[cfg(not(feature = "backend-verification"))]
    let refused = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !current(&c, b) {
        return POISONED;
    }
    if !matching(&c, b) {
        return fail(&mut c, "ticket", a >= 4 || prior);
    }
    match a {
        2 => return 0,
        3 => {
            c.codec_extradata.ticket.pointer = p;
            #[cfg(test)]
            let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse || c.faulted {
                return fail(&mut c, "commit", prior);
            }
            c.codec_extradata.ticket.status = 2;
            c.codec_extradata.ticket.counts.pending = 0;
            c.codec_extradata.creates += 1;
        }
        4 => {
            #[cfg(test)]
            let refuse = REFUSE_ROLLBACK.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.codec_extradata.ticket.status = 3;
                return fail(&mut c, "rollback", true);
            }
            c.codec_extradata.ticket = Ticket::ZERO;
        }
        5 => {
            c.codec_extradata.ticket.status = 3;
            c.codec_extradata.pending_frees += 1;
        }
        6 => {
            c.codec_extradata.frees += 1;
            #[cfg(test)]
            let refuse = REFUSE_CREDIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse || refused {
                c.codec_extradata.ticket.status = 3;
                return fail(&mut c, "credit", true);
            }
            c.codec_extradata.ticket = Ticket::ZERO;
        }
        _ => unreachable!(),
    }
    drop(c);
    #[cfg(test)]
    if a == 3 {
        hook(&AFTER_COMMIT);
    }
    // A hook may hand off the ledger even without a panic.
    let c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !current(&c, b) {
        return POISONED;
    }
    0
}
fn primary(o: Owner, fallback: &'static str) -> Fault {
    o.ledger
        .counts()
        .packet
        .primary
        .unwrap_or_else(|| Fault::new(POISONED, fallback))
}
pub unsafe fn copy_parameters(
    o: Owner,
    codec: *mut sys::AVCodecContext,
    par: *const sys::AVCodecParameters,
) -> Result<(), Fault> {
    let (b, bytes) = {
        let mut c = o.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.generation != o.generation {
            return Err(Fault::new(POISONED, "Codec extradata generation"));
        }
        let x = c.ogg_controls.rows[3];
        let b = Binding {
            generation: o.generation,
            nonce: x.nonce,
            format: x.parent,
            codec: codec as usize,
        };
        // The selected root is allocated once, before any copied extradata. The original
        // property ticket supplies its extent; logical codec length may later shorten.
        let valid = unsafe {
            !par.is_null()
                && !codec.is_null()
                && (*codec).extradata.is_null()
                && (*par).codec_id == sys::AVCodecID::AV_CODEC_ID_OPUS
                && (*par).extradata_size >= 19
                && x.ticket.status == 2
                && x.ticket.pointer == (*par).extradata as usize
                && x.ticket.counts.bytes == (*par).extradata_size as usize + 64
        };
        if !current(&c, b) || !valid {
            if current(&c, b) {
                fail(&mut c, "ticket", false);
            }
            return Err(Fault::new(
                POISONED,
                "Codec extradata original parameters binding",
            ));
        }
        (b, x.ticket.counts.bytes)
    };
    if event(o.ledger, b, 2, codec as usize, bytes) != 0 {
        return Err(primary(o, "Codec extradata reserve"));
    }
    #[cfg(test)]
    hook(&BEFORE_CALL);
    let code = unsafe { sys::avcodec_parameters_to_context(codec, par) };
    #[cfg(test)]
    hook(&AFTER_CALL);
    let p = unsafe { (*codec).extradata as usize };
    if p == 0 {
        let status = event(o.ledger, b, 4, 0, bytes);
        if code < 0 {
            return Err(crate::decode::native(code));
        }
        if status != 0 {
            return Err(primary(o, "Codec extradata rollback"));
        }
        return Err(Fault::new(
            POISONED,
            "Codec extradata missing after successful copy",
        ));
    }
    let prior = if code < 0 { PRIOR } else { 0 };
    if event(o.ledger, b, 3 | prior, p, bytes) != 0 {
        // This call has returned; free its allocated destination using the same native
        // allocator before any consuming Context destructor can see it again.
        unsafe {
            sys::av_freep((&raw mut (*codec).extradata).cast());
            (*codec).extradata_size = 0;
        }
        event(o.ledger, b, 5 | prior, p, bytes);
        return Err(if code < 0 {
            crate::decode::native(code)
        } else {
            primary(o, "Codec extradata commit")
        });
    }
    if code < 0 {
        return Err(crate::decode::native(code));
    }
    Ok(())
}
/// Called only while the sole CodecRoot still owns its native Context/Audio.
/// A mismatch retains the original charge; it never credits a foreign successor.
pub fn before_parent_free(o: Owner) {
    let mut c = o.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
    let x = c.codec_extradata;
    if x.ticket.status != 2 || c.generation != o.generation {
        return;
    }
    let b = binding(x, o.generation);
    if !current(&c, b) {
        return;
    }
    let p = x.codec as *const sys::AVCodecContext;
    let valid = unsafe {
        (*p).extradata as usize == x.ticket.pointer
            && (*p).extradata_size >= 0
            && (*p).extradata_size as usize <= x.ticket.counts.bytes - 64
    };
    if !valid {
        c.codec_extradata.ticket.status = 3;
        fail(&mut c, "pointer", true);
    }
}
/// Native Context/Audio destruction has returned, including actual extradata free.
/// This observer precedes the containing codec-root credit and format unbind.
pub fn parent_freed(o: Owner) -> Result<(), Fault> {
    let x = {
        let c = o.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.generation != o.generation {
            return Err(Fault::new(POISONED, "Codec extradata parent generation"));
        }
        c.codec_extradata
    };
    if x.ticket.status != 2 {
        return Ok(());
    }
    if event(
        o.ledger,
        binding(x, o.generation),
        6,
        x.ticket.pointer,
        x.ticket.counts.bytes,
    ) != 0
    {
        return Err(o
            .ledger
            .counts()
            .packet
            .retirement
            .unwrap_or_else(|| Fault::new(POISONED, "Codec extradata parent retirement")));
    }
    Ok(())
}
#[cfg(test)]
type Hook = std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]
fn hook(h: &'static std::thread::LocalKey<Hook>) {
    let f = h.with(|h| h.borrow_mut().take());
    if let Some(f) = f {
        f();
    }
}
#[cfg(test)]
std::thread_local! {
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static BEFORE_CALL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_CALL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}
