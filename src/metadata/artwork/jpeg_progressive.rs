//! Restricted SOF2 admission before any decoder-sized allocation. The original
//! bytes remain immutable across script, entropy and sanitized-stream passes.
//! EOI quality is deferred until every encountered supported scan is complete.
use super::*;
use super::jpeg_entropy::{Bits, Huffman};
use image::metadata::Orientation;

const SCANS: usize = 64;
const IMAGE_WORK: u64 = 32_000_000;
const JOB_WORK: u64 = 64_000_000;

pub(super) struct Work(u64);
impl Default for Work {
    fn default() -> Self {
        Self(JOB_WORK)
    }
}
impl Work {
    fn spend(&mut self, charge: u64) -> Result<(), LoadError> {
        self.0 = self
            .0
            .checked_sub(charge)
            .ok_or(LoadError::Terminal(Terminal::OverBudget))?;
        Ok(())
    }
}
fn add(a: u64, b: u64) -> Result<u64, LoadError> {
    a.checked_add(b)
        .ok_or(LoadError::Terminal(Terminal::OverBudget))
}
fn mul(a: u64, b: u64) -> Result<u64, LoadError> {
    a.checked_mul(b)
        .ok_or(LoadError::Terminal(Terminal::OverBudget))
}
fn number(n: u64) -> Result<usize, LoadError> {
    usize::try_from(n).map_err(|_| LoadError::Terminal(Terminal::OverBudget))
}
fn need(value: bool) -> Result<(), LoadError> {
    if value { Ok(()) } else { malformed() }
}
fn take<'a>(b: &'a [u8], p: &mut usize, n: usize) -> Result<&'a [u8], LoadError> {
    let end = p
        .checked_add(n)
        .filter(|v| *v <= b.len())
        .ok_or(LoadError::Terminal(Terminal::Malformed))?;
    let v = &b[*p..end];
    *p = end;
    Ok(v)
}
fn word(b: &[u8]) -> usize {
    u16::from_be_bytes([b[0], b[1]]) as usize
}
fn marker(b: &[u8], p: &mut usize, cancel: &AtomicBool) -> Result<u8, LoadError> {
    need(take(b, p, 1)? == [255])?;
    loop {
        canceled(cancel)?;
        let m = take(b, p, 1)?[0];
        if m != 255 {
            return Ok(m);
        }
    }
}
fn body<'a>(b: &'a [u8], p: &mut usize) -> Result<&'a [u8], LoadError> {
    let n = word(take(b, p, 2)?);
    need(n >= 2)?;
    take(b, p, n - 2)
}
/// Only locate the first SOF. The baseline path retains its own full gate.
pub(super) fn detect(b: &[u8], cancel: &AtomicBool) -> Result<bool, LoadError> {
    need(b.starts_with(&[255, 216]))?;
    let mut p = 2;
    for _ in 0..4096 {
        canceled(cancel)?;
        let m = marker(b, &mut p, cancel)?;
        if matches!(m,0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            return Ok(m == 0xc2);
        }
        if matches!(m, 0 | 1 | 0xd0..=0xda) {
            return malformed();
        }
        body(b, &mut p)?;
    }
    over()
}

#[derive(Clone, Copy, Default)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    q: usize,
}
#[derive(Clone, Copy, Default)]
struct Scan {
    count: usize,
    components: [usize; 3],
    tables: [u8; 3],
    ss: u8,
    se: u8,
    ah: u8,
    al: u8,
    header: usize,
    start: usize,
    end: usize,
    restart: usize,
}
pub(super) struct Script {
    pub width: usize,
    pub height: usize,
    components: [Component; 3],
    count: usize,
    hm: usize,
    vm: usize,
    mx: usize,
    my: usize,
    scans: [Scan; SCANS],
    scan_count: usize,
    quality: bool,
    pub bytes: usize,
    blocks: usize,
    charge: u64,
    pub orientation: Orientation,
}
fn tables(v: &[u8], out: &mut [Huffman; 8]) -> Result<(), LoadError> {
    let mut p = 0;
    while p < v.len() {
        let id = take(v, &mut p, 1)?[0];
        need(id >> 4 <= 1 && id & 15 <= 3)?;
        let counts: [u8; 16] = take(v, &mut p, 16)?.try_into().unwrap();
        let count: usize = counts.iter().map(|v| *v as usize).sum();
        need(count > 0 && count <= 256)?;
        let values = take(v, &mut p, count)?;
        let mut code = 0u32;
        for (i, n) in counts.iter().enumerate() {
            need(*n == 0 || code + u32::from(*n) < 1 << (i + 1))?;
            code = (code + u32::from(*n)) << 1;
        }
        need(
            values
                .iter()
                .all(|v| if id < 16 { *v <= 11 } else { v & 15 <= 10 }),
        )?;
        let t = &mut out[(id & 3) as usize + if id < 16 { 0 } else { 4 }];
        t.set(counts, values);
    }
    Ok(())
}
impl Script {
    pub(super) fn inspect(b: &[u8], cancel: &AtomicBool) -> Result<Self, LoadError> {
        canceled(cancel)?;
        if b.len() > MAX_ENCODED_BYTES {
            return over();
        }
        need(b.starts_with(&[255, 216]))?;
        let mut s = Self {
            width: 0,
            height: 0,
            components: [Component::default(); 3],
            count: 0,
            hm: 0,
            vm: 0,
            mx: 0,
            my: 0,
            scans: [Scan::default(); SCANS],
            scan_count: 0,
            quality: false,
            bytes: 0,
            blocks: 0,
            charge: 0,
            orientation: Orientation::NoTransforms,
        };
        let mut states = [[255u8; 64]; 3];
        let mut huffman: [Huffman; 8] = std::array::from_fn(|_| Huffman::default());
        let mut quant = [false; 4];
        let (mut p, mut restart, mut visits) = (2, 0, 0u64);
        let mut adobe = None;
        for _ in 0..4096 {
            canceled(cancel)?;
            let header = p;
            let m = marker(b, &mut p, cancel)?;
            if m == 0xd9 {
                need(p == b.len() && s.scan_count > 0)?;
                s.quality = states[..s.count].iter().flatten().all(|v| *v == 0);
                if adobe.is_some() && (adobe != Some(1) || s.count != 3) {
                    return unsupported();
                }
                return Ok(s);
            }
            if matches!(m, 0 | 1 | 0xd0..=0xd8) {
                return malformed();
            }
            let v = body(b, &mut p)?;
            match m {
                0xc2 => {
                    need(s.count == 0 && v.len() >= 6)?;
                    if v[0] != 8 || !matches!(v[5], 1 | 3) {
                        return unsupported();
                    }
                    s.height = word(&v[1..]);
                    s.width = word(&v[3..]);
                    s.count = v[5] as usize;
                    need(v.len() == 6 + 3 * s.count && s.width > 0 && s.height > 0)?;
                    if s.width > MAX_DIMENSION as usize
                        || s.height > MAX_DIMENSION as usize
                        || mul(s.width as u64, s.height as u64)? > MAX_SOURCE_PIXELS
                    {
                        return over();
                    }
                    for i in 0..s.count {
                        let c = &v[6 + 3 * i..9 + 3 * i];
                        need(!s.components[..i].iter().any(|v| v.id == c[0]) && c[2] <= 3)?;
                        s.components[i] = Component {
                            id: c[0],
                            h: (c[1] >> 4) as usize,
                            v: (c[1] & 15) as usize,
                            q: c[2] as usize,
                        };
                    }
                    // The pin selects RGB for these ordered IDs regardless of
                    // APP14. Only grayscale/YCbCr routes are qualified here.
                    if s.count == 3
                        && [s.components[0].id, s.components[1].id, s.components[2].id] == *b"RGB"
                    {
                        return unsupported();
                    }
                    let c = s.components[0];
                    if !(1..=2).contains(&c.h)
                        || !(1..=2).contains(&c.v)
                        || (s.count == 1 && (c.h != 1 || c.v != 1))
                        || s.components[1..s.count]
                            .iter()
                            .any(|c| c.h != 1 || c.v != 1)
                    {
                        return unsupported();
                    }
                    s.hm = c.h;
                    s.vm = c.v;
                    s.mx = s.width.div_ceil(8 * s.hm);
                    s.my = s.height.div_ceil(8 * s.vm);
                    s.ledger(b.len())?;
                }
                0xdb => {
                    if s.scan_count != 0 {
                        return unsupported();
                    }
                    need(!v.is_empty())?;
                    let mut q = 0;
                    while q < v.len() {
                        let id = take(v, &mut q, 1)?[0];
                        if id >> 4 != 0 {
                            return unsupported();
                        }
                        need(id <= 3)?;
                        need(take(v, &mut q, 64)?.iter().all(|v| *v != 0))?;
                        quant[id as usize] = true;
                    }
                }
                0xc4 => {
                    need(!v.is_empty())?;
                    tables(v, &mut huffman)?;
                }
                0xdd => {
                    need(v.len() == 2)?;
                    restart = word(v);
                }
                0xda => {
                    need(s.count != 0 && v.len() >= 4)?;
                    if s.scan_count == SCANS {
                        return over();
                    }
                    let mut scan = Scan {
                        count: v[0] as usize,
                        header,
                        start: p,
                        restart,
                        ..Scan::default()
                    };
                    need(
                        scan.count > 0
                            && scan.count <= s.count
                            && v.len() == 1 + 2 * scan.count + 3,
                    )?;
                    for i in 0..scan.count {
                        let id = v[1 + 2 * i];
                        let c = s.components[..s.count]
                            .iter()
                            .position(|c| c.id == id)
                            .ok_or(LoadError::Terminal(Terminal::Malformed))?;
                        need(!scan.components[..i].contains(&c))?;
                        scan.components[i] = c;
                        scan.tables[i] = v[2 + 2 * i];
                        need(
                            scan.tables[i] >> 4 <= 3
                                && scan.tables[i] & 15 <= 3
                                && quant[s.components[c].q],
                        )?;
                    }
                    scan.ss = v[v.len() - 3];
                    scan.se = v[v.len() - 2];
                    scan.ah = v[v.len() - 1] >> 4;
                    scan.al = v[v.len() - 1] & 15;
                    need(
                        scan.ss <= scan.se
                            && scan.se <= 63
                            && (scan.ss != 0 || scan.se == 0)
                            && (scan.ss == 0 || scan.count == 1),
                    )?;
                    if scan.ah > 3 || scan.al > 3 {
                        return unsupported();
                    }
                    need(scan.ah == 0 || scan.ah == scan.al + 1)?;
                    for i in 0..scan.count {
                        let c = scan.components[i];
                        need(scan.ss == 0 || states[c][0] != 255)?;
                        let table = if scan.ss == 0 {
                            (scan.tables[i] >> 4) as usize
                        } else {
                            4 + (scan.tables[i] & 15) as usize
                        };
                        // The pinned DC path requires its table even on refinement.
                        need(huffman[table].present)?;
                        for k in scan.ss..=scan.se {
                            let state = &mut states[c][k as usize];
                            need(if scan.ah == 0 {
                                *state == 255
                            } else {
                                *state == scan.ah
                            })?;
                            *state = scan.al;
                        }
                    }
                    visits = add(
                        visits,
                        mul(s.units(&scan)? as u64, u64::from(scan.se - scan.ss + 1))?,
                    )?;
                    s.charge = add(mul(2, visits)?, mul(128, s.blocks as u64)?)?;
                    if s.charge > IMAGE_WORK {
                        return over();
                    }
                    // Locate the end, preserving stuffed bytes and restart markers.
                    let mut checked_at = p;
                    loop {
                        // A token can consume two bytes (FF00/RST). Check by
                        // actual cursor distance before it reaches 64 KiB.
                        if p - checked_at >= 65534 {
                            canceled(cancel)?;
                            checked_at = p;
                        }
                        let at = p;
                        let n = take(b, &mut p, 1)?[0];
                        if n != 255 {
                            continue;
                        }
                        let mut n = take(b, &mut p, 1)?[0];
                        let mut fill = false;
                        while n == 255 {
                            canceled(cancel)?;
                            fill = true;
                            n = take(b, &mut p, 1)?[0];
                        }
                        if n == 0 {
                            need(!fill)?;
                            continue;
                        }
                        if (0xd0..=0xd7).contains(&n) {
                            continue;
                        }
                        p = at;
                        break;
                    }
                    scan.end = p;
                    s.scans[s.scan_count] = scan;
                    s.scan_count += 1;
                }
                0xe1 => {
                    if let Some(exif) = v.strip_prefix(b"Exif\0\0") {
                        s.orientation =
                            Orientation::from_exif_chunk(exif).unwrap_or(Orientation::NoTransforms);
                    }
                }
                0xee => {
                    if v.starts_with(b"Adobe") {
                        need(v.len() == 12)?;
                        if adobe.is_some_and(|old| old != v[11]) {
                            return unsupported();
                        }
                        adobe = Some(v[11]);
                    }
                }
                0xe0..=0xef | 0xfe => (),
                _ => return unsupported(),
            }
        }
        over()
    }
    fn ledger(&mut self, encoded: usize) -> Result<(), LoadError> {
        let mut blocks = 0u64;
        let mut scratch = 0u64;
        for c in &self.components[..self.count] {
            blocks = add(
                blocks,
                mul(
                    mul(self.mx as u64, self.my as u64)?,
                    mul(c.h as u64, c.v as u64)?,
                )?,
            )?;
            let stride = mul(mul(self.mx as u64, c.h as u64)?, 8)?;
            scratch = add(scratch, mul(mul(stride, c.v as u64)?, 16)?)?;
            if self.hm != 1 || self.vm != 1 {
                let ratio = mul((self.hm / c.h) as u64, (self.vm / c.v) as u64)?;
                scratch = add(
                    scratch,
                    add(
                        add(
                            mul(mul(stride, c.v as u64)?, 4)?,
                            mul(mul(mul(stride, c.v as u64)?, ratio)?, 2)?,
                        )?,
                        mul(mul(stride, ratio)?, 16)?,
                    )?,
                )?;
            }
        }
        if self.hm != 1 || self.vm != 1 {
            scratch = add(
                scratch,
                mul(
                    mul(mul(self.mx as u64, self.components[0].h as u64)?, 8)?,
                    2,
                )?,
            )?;
        }
        let mut total = add(mul(encoded as u64, 2)?, mul(blocks, 136)?)?;
        total = add(total, mul(mul(self.width as u64, self.height as u64)?, 3)?)?;
        // Charge the largest admitted card sample as well as decoder overhead.
        // Verifier masks retire before sanitized decode; decoder coefficients,
        // scratch and sanitized input retire before sampling the retained RGB.
        // This conservative ledger covers those distinct peaks without relying
        // on the former table-only256px allowance for a512px request.
        total = add(
            total,
            add(scratch, u64::from(MAX_CARD_EDGE).pow(2) * 4 + 1024 * 1024)?,
        )?;
        if total > JOB_BYTES as u64 {
            return over();
        }
        self.bytes = number(total)?;
        self.blocks = number(blocks)?;
        Ok(())
    }
    fn units(&self, s: &Scan) -> Result<usize, LoadError> {
        if s.count == 1 {
            let c = self.components[s.components[0]];
            number(mul(
                mul(self.width as u64, c.h as u64)?.div_ceil((8 * self.hm) as u64),
                mul(self.height as u64, c.v as u64)?.div_ceil((8 * self.vm) as u64),
            )?)
        } else {
            let factors: usize = s.components[..s.count]
                .iter()
                .map(|c| self.components[*c].h * self.components[*c].v)
                .sum();
            number(mul(mul(self.mx as u64, self.my as u64)?, factors as u64)?)
        }
    }
    /// Charge once/candidate from the Core-load token, then prove all encountered
    /// entropy. No masks/safe/decoder allocation precedes the complete ledger.
    pub(super) fn verify(
        &self,
        b: &[u8],
        cancel: &AtomicBool,
        work: &mut Work,
    ) -> Result<(), LoadError> {
        work.spend(self.charge)?;
        checkpoint(cancel, 5)?;
        let mut masks = vec![0u64; self.blocks];
        let mut huffman: [Huffman; 8] = std::array::from_fn(|_| Huffman::default());
        let mut header = 2;
        let mut progress = Progress {
            cancel,
            blocks: 0,
            coefficients: 0,
        };
        for s in &self.scans[..self.scan_count] {
            while header <= s.header {
                canceled(cancel)?;
                let at = header;
                let m = marker(b, &mut header, cancel)?;
                let v = body(b, &mut header)?;
                if m == 0xc4 {
                    tables(v, &mut huffman)?;
                }
                if at == s.header {
                    break;
                }
            }
            let entropy = &b[s.start..s.end];
            let mut bits = Bits::new(entropy);
            let (mut eob, mut rst, mut units) = (0usize, 0u8, 0usize);
            let mut dc = [0i32; 3];
            let (nx, ny) = if s.count == 1 {
                let c = self.components[s.components[0]];
                (
                    (self.width * c.h).div_ceil(8 * self.hm),
                    (self.height * c.v).div_ceil(8 * self.vm),
                )
            } else {
                (self.mx, self.my)
            };
            for y in 0..ny {
                for x in 0..nx {
                    if units > 0 && s.restart != 0 && units % s.restart == 0 {
                        need(eob == 0)?;
                        need(marker(entropy, bits.boundary()?, cancel)? == 0xd0 + rst)?;
                        rst = (rst + 1) & 7;
                        dc = [0; 3];
                    }
                    for i in 0..s.count {
                        let ci = s.components[i];
                        let c = self.components[ci];
                        let (vx, hx) = if s.count == 1 { (1, 1) } else { (c.v, c.h) };
                        let base: usize = self.components[..ci]
                            .iter()
                            .map(|c| self.mx * self.my * c.h * c.v)
                            .sum();
                        for v in 0..vx {
                            for h in 0..hx {
                                progress.block()?;
                                let index = base
                                    + if s.count == 1 {
                                        x + y * self.mx * c.h
                                    } else {
                                        x * c.h + h + (y * c.v + v) * self.mx * c.h
                                    };
                                let mask = masks
                                    .get_mut(index)
                                    .ok_or(LoadError::Terminal(Terminal::Malformed))?;
                                let selector = s.tables[i];
                                if s.ss == 0 {
                                    if s.ah == 0 {
                                        let n =
                                            huffman[(selector >> 4) as usize].symbol(&mut bits)?;
                                        need(n <= 11)?;
                                        let mut value = bits.value(n)? as i32;
                                        if n != 0 && value < 1 << (n - 1) {
                                            value -= (1 << n) - 1;
                                        }
                                        dc[ci] = dc[ci]
                                            .checked_add(value)
                                            .ok_or(LoadError::Terminal(Terminal::Malformed))?;
                                        need(
                                            i64::from(dc[ci]).abs() * (1i64 << s.al)
                                                + (1i64 << s.al)
                                                - 1
                                                <= 32767,
                                        )?;
                                    } else {
                                        bits.bit()?;
                                    }
                                } else {
                                    ac(
                                        &mut bits,
                                        &huffman[4 + (selector & 15) as usize],
                                        s,
                                        mask,
                                        &mut eob,
                                        &mut progress,
                                    )?;
                                }
                            }
                        }
                    }
                    units += 1;
                }
            }
            need(eob == 0)?;
            need(*bits.boundary()? == entropy.len())?;
            header = s.end;
        }
        canceled(cancel)?;
        // M1: malformed encountered entropy has precedence over coarse quality.
        if !self.quality {
            return unsupported();
        }
        Ok(())
    }
    pub(super) fn sanitize(&self, b: &[u8], cancel: &AtomicBool) -> Result<Vec<u8>, LoadError> {
        canceled(cancel)?;
        let mut out = Vec::with_capacity(b.len());
        out.extend_from_slice(&[255, 216]);
        let (mut p, mut scan) = (2, 0);
        loop {
            canceled(cancel)?;
            let m = marker(b, &mut p, cancel)?;
            if m == 0xd9 {
                out.extend_from_slice(&[255, 217]);
                return Ok(out);
            }
            let start = p;
            body(b, &mut p)?;
            if matches!(m, 0xc2 | 0xc4 | 0xdb | 0xdd | 0xda) {
                out.extend_from_slice(&[255, m]);
                out.extend_from_slice(&b[start..p]);
            }
            if m == 0xda {
                let s = self
                    .scans
                    .get(scan)
                    .filter(|_| scan < self.scan_count)
                    .ok_or(LoadError::Terminal(Terminal::Malformed))?;
                need(p == s.start)?;
                for chunk in b[p..s.end].chunks(65536) {
                    canceled(cancel)?;
                    out.extend_from_slice(chunk);
                }
                p = s.end;
                scan += 1;
            }
        }
    }
}
struct Progress<'a> {
    cancel: &'a AtomicBool,
    blocks: usize,
    coefficients: usize,
}
impl Progress<'_> {
    fn block(&mut self) -> Result<(), LoadError> {
        self.blocks += 1;
        if self.blocks & 127 == 0 {
            canceled(self.cancel)?;
        }
        Ok(())
    }
    fn coefficient(&mut self) -> Result<(), LoadError> {
        self.coefficients += 1;
        if self.coefficients & 4095 == 0 {
            canceled(self.cancel)?;
        }
        Ok(())
    }
}
fn ac(
    bits: &mut Bits<'_>,
    table: &Huffman,
    s: &Scan,
    mask: &mut u64,
    eob: &mut usize,
    progress: &mut Progress<'_>,
) -> Result<(), LoadError> {
    let mut k = s.ss as usize;
    let end = s.se as usize;
    if s.ah == 0 {
        if *eob > 0 {
            *eob -= 1;
            return Ok(());
        }
        while k <= end {
            progress.coefficient()?;
            let rs = table.symbol(bits)?;
            let (run, size) = ((rs >> 4) as usize, rs & 15);
            need(size <= 10)?;
            if size != 0 {
                k += run;
                need(k <= end)?;
                bits.value(size)?;
                *mask |= 1u64 << k;
                k += 1;
            } else if run == 15 {
                k += 16;
                need(k <= end + 1)?;
            } else {
                *eob = (1usize << run) + bits.value(run as u8)? as usize - 1;
                break;
            }
        }
    } else {
        if *eob == 0 {
            while k <= end {
                progress.coefficient()?;
                let rs = table.symbol(bits)?;
                let (run, size) = ((rs >> 4) as usize, rs & 15);
                need(size <= 1)?;
                if size == 0 && run != 15 {
                    *eob = (1usize << run) + bits.value(run as u8)? as usize;
                    break;
                }
                if size != 0 {
                    bits.bit()?;
                }
                let mut zeros = if size != 0 { run } else { 16 };
                let mut placed = false;
                while k <= end {
                    progress.coefficient()?;
                    if *mask & (1u64 << k) != 0 {
                        bits.bit()?;
                    } else if zeros > 0 {
                        zeros -= 1;
                        if size == 0 && zeros == 0 {
                            k += 1;
                            placed = true;
                            break;
                        }
                    } else {
                        *mask |= 1u64 << k;
                        k += 1;
                        placed = true;
                        break;
                    }
                    k += 1;
                }
                need(placed)?;
            }
        }
        if *eob != 0 {
            while k <= end {
                progress.coefficient()?;
                if *mask & (1u64 << k) != 0 {
                    bits.bit()?;
                }
                k += 1;
            }
            *eob -= 1;
        }
    }
    Ok(())
}
