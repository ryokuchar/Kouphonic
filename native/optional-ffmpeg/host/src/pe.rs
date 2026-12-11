//! Bounded PE32+ import/delay/forward graph parsing. No image execution.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Import {
    pub dll: String,
    pub symbol: String,
    pub delay: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Export {
    pub executable: bool,
    pub forward: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Image {
    pub machine: u16,
    pub imports: Vec<Import>,
    pub exports: BTreeMap<String, Export>,
}
struct Pe<'a> {
    b: &'a [u8],
    sections: Vec<(u32, u32, u32, u32, u32)>,
    directories: Vec<(u32, u32)>,
}
type Result<T> = std::result::Result<T, String>;
impl<'a> Pe<'a> {
    fn bytes(&self, p: usize, n: usize) -> Result<&'a [u8]> {
        self.b
            .get(p..p.checked_add(n).ok_or("PE overflow")?)
            .ok_or("PE extent".into())
    }
    fn u16(&self, p: usize) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(p, 2)?.try_into().unwrap()))
    }
    fn u32(&self, p: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(p, 4)?.try_into().unwrap()))
    }
    fn u64(&self, p: usize) -> Result<u64> {
        Ok(u64::from_le_bytes(self.bytes(p, 8)?.try_into().unwrap()))
    }
    fn rva(&self, r: u32, n: usize) -> Result<usize> {
        for &(va, virtual_n, raw, raw_n, _) in &self.sections {
            if r >= va && r - va < virtual_n.max(raw_n) {
                let d = (r - va) as usize;
                if d.checked_add(n).is_some_and(|e| e <= raw_n as usize) {
                    let p = raw as usize + d;
                    self.bytes(p, n)?;
                    return Ok(p);
                }
            }
        }
        Err("Unmapped PE RVA".into())
    }
    fn string(&self, r: u32) -> Result<String> {
        let p = self.rva(r, 1)?;
        let mut bytes = Vec::new();
        for i in 0..1024 {
            let c = self.bytes(p + i, 1)?[0];
            if c == 0 {
                return String::from_utf8(bytes).map_err(|_| "PE string encoding".into());
            }
            if !(0x20..=0x7e).contains(&c) {
                return Err("PE string character".into());
            }
            bytes.push(c);
        }
        Err("PE string limit".into())
    }
    fn directory(&self, i: usize) -> (u32, u32) {
        self.directories.get(i).copied().unwrap_or_default()
    }
    fn imports(&self, delay: bool, out: &mut Vec<Import>) -> Result<()> {
        let (r, len) = self.directory(if delay { 13 } else { 1 });
        if r == 0 {
            if len != 0 {
                return Err("PE empty directory".into());
            }
            return Ok(());
        }
        let stride = if delay { 32 } else { 20 };
        let p = self.rva(r, len as usize)?;
        for i in 0..(len as usize / stride).min(1024) {
            let d = p + i * stride;
            if self.bytes(d, stride)?.iter().all(|v| *v == 0) {
                return Ok(());
            }
            let (name, thunk) = if delay {
                if self.u32(d)? != 1 {
                    return Err("Only RVA delay descriptors admitted".into());
                }
                (self.u32(d + 4)?, self.u32(d + 16)?)
            } else {
                let original = self.u32(d)?;
                (
                    self.u32(d + 12)?,
                    if original != 0 {
                        original
                    } else {
                        self.u32(d + 16)?
                    },
                )
            };
            let dll = self.string(name)?.to_ascii_lowercase();
            let t = self.rva(thunk, 8)?;
            let mut ended = false;
            for j in 0..16384 {
                let v = self.u64(t + j * 8)?;
                if v == 0 {
                    ended = true;
                    break;
                }
                let symbol = if v & (1 << 63) != 0 {
                    format!("#{}", v & 0xffff)
                } else {
                    self.string(
                        u32::try_from(v)
                            .map_err(|_| "PE thunk RVA")?
                            .checked_add(2)
                            .ok_or("PE thunk overflow")?,
                    )?
                };
                out.push(Import {
                    dll: dll.clone(),
                    symbol,
                    delay,
                });
                if out.len() > 32768 {
                    return Err("PE import limit".into());
                }
            }
            if !ended {
                return Err("PE thunk terminator missing".into());
            }
        }
        Err("PE descriptor terminator missing".into())
    }
}
pub fn inspect(b: &[u8]) -> Result<Image> {
    if b.len() > 64 * 1024 * 1024 {
        return Err("PE file limit".into());
    }
    let mut pe = Pe {
        b,
        sections: Vec::new(),
        directories: Vec::new(),
    };
    if pe.bytes(0, 2)? != b"MZ" {
        return Err("PE DOS signature".into());
    }
    let h = pe.u32(0x3c)? as usize;
    if pe.bytes(h, 4)? != b"PE\0\0" {
        return Err("PE signature".into());
    }
    let machine = pe.u16(h + 4)?;
    if machine != 0x8664 || pe.u16(h + 24)? != 0x20b {
        return Err("Windows x64 PE32+ required".into());
    }
    let opt_len = pe.u16(h + 20)? as usize;
    let dirs = pe.u32(h + 24 + 108)? as usize;
    if dirs > 16 || opt_len < 112 + dirs * 8 {
        return Err("PE optional header".into());
    }
    for i in 0..dirs {
        pe.directories
            .push((pe.u32(h + 24 + 112 + i * 8)?, pe.u32(h + 24 + 116 + i * 8)?));
    }
    let ns = pe.u16(h + 6)? as usize;
    if ns == 0 || ns > 96 {
        return Err("PE section count".into());
    }
    for i in 0..ns {
        let s = h + 24 + opt_len + i * 40;
        pe.sections.push((
            pe.u32(s + 12)?,
            pe.u32(s + 8)?,
            pe.u32(s + 20)?,
            pe.u32(s + 16)?,
            pe.u32(s + 36)?,
        ));
    }
    let mut imports = Vec::new();
    pe.imports(false, &mut imports)?;
    pe.imports(true, &mut imports)?;
    imports.sort_by(|a, b| (&a.dll, &a.symbol, a.delay).cmp(&(&b.dll, &b.symbol, b.delay)));
    let mut exports = BTreeMap::new();
    let (r, len) = pe.directory(0);
    if r != 0 {
        let e = pe.rva(r, 40)?;
        let base = pe.u32(e + 16)?;
        let nf = pe.u32(e + 20)? as usize;
        let nn = pe.u32(e + 24)? as usize;
        if nf > 32768 || nn > nf {
            return Err("PE export limit".into());
        }
        let functions = pe.rva(pe.u32(e + 28)?, nf * 4)?;
        let names = pe.rva(pe.u32(e + 32)?, nn * 4)?;
        let ordinals = pe.rva(pe.u32(e + 36)?, nn * 2)?;
        let mut by_index = BTreeMap::new();
        for i in 0..nf {
            let v = pe.u32(functions + i * 4)?;
            if v == 0 {
                continue;
            }
            let forward = if v >= r && v.checked_sub(r).is_some_and(|d| d < len) {
                Some(pe.string(v)?)
            } else {
                None
            };
            let executable = forward.is_none()
                && pe.sections.iter().any(|&(va, vn, _, rn, ch)| {
                    v >= va && v - va < vn.max(rn) && ch & 0x20000000 != 0
                });
            let export = Export {
                executable,
                forward,
            };
            exports.insert(format!("#{}", base + i as u32), export.clone());
            by_index.insert(i, export);
        }
        for i in 0..nn {
            let index = pe.u16(ordinals + i * 2)? as usize;
            let ex = by_index.get(&index).ok_or("PE export ordinal")?.clone();
            if exports
                .insert(pe.string(pe.u32(names + i * 4)?)?, ex)
                .is_some()
            {
                return Err("Duplicate PE export".into());
            }
        }
    }
    Ok(Image {
        machine,
        imports,
        exports,
    })
}
