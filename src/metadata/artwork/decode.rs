//! Narrow bounded decoder admission. PNG ancillary metadata is stripped before
//! the decoder. Baseline retains its complete single-scan gate; restricted
//! progressive JPEG has a separate full allocation/work/completeness admission.
use super::*;
use image::{ColorType, ImageDecoder, Limits, metadata::Orientation};
use std::{borrow::Cow, io::Cursor};

/// Walk first without an output allocation. Most embedded images contain no
/// discarded chunks and can be decoded from their original bytes. Otherwise
/// copy only the admitted bytes, never reserving space for stripped metadata.
fn sanitized<'a, T>(
    b: &'a [u8],
    mut walk: impl FnMut(&mut dyn FnMut(&[u8])) -> Result<T, LoadError>,
) -> Result<(Cow<'a, [u8]>, T), LoadError> {
    let mut bytes = 0;
    let info = walk(&mut |chunk| bytes += chunk.len())?;
    if bytes == b.len() {
        return Ok((Cow::Borrowed(b), info));
    }
    let mut safe = Vec::with_capacity(bytes);
    walk(&mut |chunk| safe.extend_from_slice(chunk))?;
    Ok((Cow::Owned(safe), info))
}

pub(super) fn supported(b: &[u8]) -> bool {
    b.starts_with(b"\x89PNG\r\n\x1a\n")
        || b.starts_with(b"\xff\xd8")
        || b.starts_with(b"BM")
        || b.starts_with(b"GIF87a")
        || b.starts_with(b"GIF89a")
}
fn le16(b: &[u8]) -> u32 {
    u16::from_le_bytes(b[..2].try_into().unwrap()) as u32
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn bitmap(b: &[u8]) -> Result<(), LoadError> {
    let h = slice(b, 0, 54)?;
    let dib = le32(&h[14..]);
    if !matches!(dib, 40 | 52 | 56 | 108 | 124) {
        return unsupported();
    }
    slice(b, 14, dib as usize)?;
    let w = i32::from_le_bytes(h[18..22].try_into().unwrap());
    let hgt = i32::from_le_bytes(h[22..26].try_into().unwrap());
    if w <= 0 || hgt == 0 || hgt == i32::MIN {
        return malformed();
    }
    dimensions(w as u32, hgt.unsigned_abs())?;
    let bits = le16(&h[28..]);
    let compression = le32(&h[30..]);
    if le16(&h[26..]) != 1
        || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32)
        || !(compression == 0 || compression == 3 && matches!(bits, 16 | 32))
    {
        return unsupported();
    }
    let start = le32(&h[10..]) as usize;
    let palette = le32(&h[46..]);
    if palette > 256 || bits <= 8 && palette > 1 << bits {
        return malformed();
    }
    let colors = if bits <= 8 && palette == 0 {
        1 << bits
    } else {
        palette
    };
    let masks = if compression == 3 && dib == 40 { 12 } else { 0 };
    if start < 14 + dib as usize + colors as usize * 4 + masks {
        return malformed();
    }
    let stride = (w as u64 * bits as u64).div_ceil(32) * 4;
    let end = start as u64 + stride * hgt.unsigned_abs() as u64;
    if le32(&h[2..]) as usize != b.len() || end > b.len() as u64 {
        return malformed();
    }
    Ok(())
}
fn static_gif_chunks(
    b: &[u8],
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(&[u8]),
) -> Result<(), LoadError> {
    let h = slice(b, 0, 13)?;
    let (w, hgt) = (le16(&h[6..]), le16(&h[8..]));
    dimensions(w, hgt)?;
    // Preserve the established static-GIF admission cap. Direct indexed
    // thumbnail sampling reduces scratch without expanding the accepted set.
    if u64::from(w) * u64::from(hgt) > 3_000_000 {
        return over();
    }
    let mut p = 13;
    if h[10] & 128 != 0 {
        p += 3usize << ((h[10] & 7) + 1);
    }
    slice(b, 0, p)?;
    emit(&b[..p]);
    let mut images = 0;
    for _ in 0..4096 {
        canceled(cancel)?;
        let start = p;
        let kind = slice(b, p, 1)?[0];
        p += 1;
        let mut keep = kind == 0x2c;
        match kind {
            0x3b => {
                return if images == 1 && p == b.len() {
                    emit(&b[p - 1..p]);
                    Ok(())
                } else {
                    malformed()
                };
            }
            0x2c => {
                images += 1;
                if images != 1 {
                    return unsupported();
                }
                let f = slice(b, p, 9)?;
                p += 9;
                let (fw, fh) = (le16(&f[4..]), le16(&f[6..]));
                if fw == 0 || fh == 0 || le16(f) + fw > w || le16(&f[2..]) + fh > hgt {
                    return malformed();
                }
                if f[8] & 0x18 != 0 {
                    return malformed();
                }
                if f[8] & 128 != 0 {
                    p += 3usize << ((f[8] & 7) + 1);
                }
                let code = slice(b, p, 1)?[0];
                p += 1;
                if !(2..=8).contains(&code) {
                    return malformed();
                }
            }
            0x21 => {
                let label = slice(b, p, 1)?[0];
                p += 1;
                // Plain Text consumes GCE scope; stripping it would transfer
                // transparency to the wrong subsequent graphic.
                if label == 0x01 {
                    return unsupported();
                }
                if label == 0xf9 {
                    let gce = slice(b, p, 6)?;
                    if gce[0] != 4 || gce[5] != 0 || gce[1] & 0xe0 != 0 {
                        return malformed();
                    }
                    keep = true;
                }
                // Discard comments, ICC/XMP/application and text extensions.
                // The image decoder never materializes their metadata buffers.
            }
            _ => return malformed(),
        }
        // Each sub-block spends encoded input; at most8MiB, no frame allocation.
        loop {
            canceled(cancel)?;
            let n = slice(b, p, 1)?[0] as usize;
            p += 1;
            slice(b, p, n)?;
            p += n;
            if n == 0 {
                break;
            }
        }
        if keep {
            emit(&b[start..p]);
        }
    }
    over()
}
fn static_gif<'a>(b: &'a [u8], cancel: &AtomicBool) -> Result<Cow<'a, [u8]>, LoadError> {
    sanitized(b, |emit| static_gif_chunks(b, cancel, emit)).map(|(bytes, ())| bytes)
}

// image-rs uses this same decoder but does not expose strict end-code control
// or a final drain. Decode indexed pixels once; no second entropy decoder.
fn gif_thumbnail(
    b: &[u8],
    edge: u32,
    cancel: &AtomicBool,
) -> Result<(u32, u32, Vec<u8>), LoadError> {
    let safe = static_gif(b, cancel)?;
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::Indexed);
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    options.set_memory_limit(gif::MemoryLimit::Bytes(
        std::num::NonZeroU64::new(4 * 1024 * 1024).unwrap(),
    ));
    let mut decoder = options
        .read_info(Cursor::new(&safe))
        .map_err(|_| LoadError::Terminal(Terminal::Malformed))?;
    let (w, h) = (u32::from(decoder.width()), u32::from(decoder.height()));
    let frame = decoder
        .next_frame_info()
        .map_err(|_| LoadError::Terminal(Terminal::Malformed))?
        .ok_or(LoadError::Terminal(Terminal::Malformed))?;
    let (left, top, fw, fh, transparent) = (
        frame.left as u32,
        frame.top as u32,
        frame.width as u32,
        frame.height as u32,
        frame.transparent,
    );
    if fw == 0 || fh == 0 || left + fw > w || top + fh > h {
        return malformed();
    }
    let palette = decoder
        .palette()
        .map_err(|_| LoadError::Terminal(Terminal::Malformed))?
        .to_vec();
    if palette.len() > 768 || palette.len() % 3 != 0 {
        return malformed();
    }
    checkpoint(cancel, 2)?;
    let mut indices = vec![0; fw as usize * fh as usize];
    decoder
        .read_into_buffer(&mut indices)
        .map_err(|_| LoadError::Terminal(Terminal::Malformed))?;
    canceled(cancel)?;
    // Filling the expected pixels is insufficient: demand one more indexed
    // pixel. Only DataEnd after the strict EOI check may report false. Extra
    // output, missing EOI, truncation, or a bad drain is malformed.
    if decoder
        .fill_buffer(&mut [0u8; 1])
        .map_err(|_| LoadError::Terminal(Terminal::Malformed))?
    {
        return malformed();
    }
    if decoder
        .next_frame_info()
        .map_err(|_| LoadError::Terminal(Terminal::Malformed))?
        .is_some()
    {
        return unsupported();
    }
    canceled(cancel)?;
    // Validate every index, including pixels omitted by thumbnail sampling.
    // Bad data outside the sampled rows must still reject this candidate.
    for y in 0..fh {
        canceled(cancel)?;
        for x in 0..fw {
            let index = indices[(y * fw + x) as usize];
            if index as usize >= palette.len() / 3 {
                return malformed();
            }
        }
    }
    checkpoint(cancel, 3)?;
    // Read the admitted indices directly. Area integration includes transparent
    // canvas margins without a source-sized RGBA canvas or a second decoder.
    sample_area::<false>(w, h, edge, cancel, |sx, sy| {
        if sx < left || sx >= left + fw || sy < top || sy >= top + fh {
            return [0; 4];
        }
        let index = indices[((sy - top) * fw + sx - left) as usize];
        let rgb = &palette[index as usize * 3..index as usize * 3 + 3];
        [
            rgb[0],
            rgb[1],
            rgb[2],
            if transparent == Some(index) { 0 } else { 255 },
        ]
    })
}

/// Bounded master-to-presentation reduction. The caller charges both the input
/// backing and this at-most-edge-square output before calling. No upscaling,
/// color-profile transform or source-sized intermediate representation occurs.
pub(super) fn resample_rgba(
    w: u32,
    h: u32,
    rgba: &[u8],
    edge: u32,
    cancel: &AtomicBool,
) -> Result<(u32, u32, Vec<u8>), LoadError> {
    canceled(cancel)?;
    dimensions(w, h)?;
    if edge == 0 || edge > MAX_CARD_EDGE || rgba.len() != w as usize * h as usize * 4 {
        return Err(LoadError::InvalidRequest);
    }
    sample_area::<false>(w, h, edge, cancel, |x, y| {
        rgba[((y * w + x) * 4) as usize..][..4].try_into().unwrap()
    })
}

/// Exact box coverage in integer target-coordinate units. Average alpha and
/// premultiplied encoded RGB, then return straight-alpha RGBA8. Transparent RGB
/// cannot bleed into visible edges. Existing non-reduced pixels remain exact.
/// No coefficient tables, full RGBA conversion or float accumulation is needed.
fn sample_area<const OPAQUE: bool>(
    w: u32,
    h: u32,
    edge: u32,
    cancel: &AtomicBool,
    pixel: impl Fn(u32, u32) -> [u8; 4],
) -> Result<(u32, u32, Vec<u8>), LoadError> {
    let (tw, th) = thumbnail_dimensions(w, h, edge);
    let mut out = vec![0; tw as usize * th as usize * 4];
    if (tw, th) == (w, h) {
        for y in 0..h {
            canceled(cancel)?;
            for x in 0..w {
                let at = ((y * w + x) * 4) as usize;
                out[at..at + 4].copy_from_slice(&pixel(x, y));
            }
        }
    } else {
        // Each output box's weights sum to w*h. Even the worst admitted
        // 255*255*4,000,000 color/alpha sum fits comfortably in u64. Across
        // output boxes at most (w+tw)*(h+th) source samples are visited.
        let weight = u64::from(w) * u64::from(h);
        for y in 0..th {
            canceled(cancel)?;
            let y0 = y * h;
            let y1 = (y + 1) * h;
            let rows = y0 / th..y1.div_ceil(th);
            for x in 0..tw {
                let x0 = x * w;
                let x1 = (x + 1) * w;
                let columns = x0 / tw..x1.div_ceil(tw);
                let mut alpha = 0u64;
                let mut rgb = [0u64; 3];
                for sy in rows.clone() {
                    canceled(cancel)?;
                    let wy = y1.min((sy + 1) * th) - y0.max(sy * th);
                    for sx in columns.clone() {
                        let wx = x1.min((sx + 1) * tw) - x0.max(sx * tw);
                        let p = pixel(sx, sy);
                        let coverage = u64::from(wx * wy);
                        let a = if OPAQUE {
                            coverage
                        } else {
                            let a = u64::from(p[3]) * coverage;
                            alpha += a;
                            a
                        };
                        for channel in 0..3 {
                            rgb[channel] += u64::from(p[channel]) * a;
                        }
                    }
                }
                let at = ((y * tw + x) * 4) as usize;
                if OPAQUE {
                    // The common factor of 255 cancels before rounding.
                    alpha = weight;
                    out[at + 3] = 255;
                } else {
                    out[at + 3] = ((alpha + weight / 2) / weight) as u8;
                }
                if let Some(alpha) = std::num::NonZeroU64::new(alpha) {
                    for channel in 0..3 {
                        out[at + channel] = ((rgb[channel] + alpha.get() / 2) / alpha.get()) as u8;
                    }
                }
            }
        }
    }
    canceled(cancel)?;
    Ok((tw, th, out))
}

fn thumbnail_dimensions(w: u32, h: u32, edge: u32) -> (u32, u32) {
    if w <= edge && h <= edge {
        (w, h)
    } else if w >= h {
        (
            edge,
            ((u64::from(h) * u64::from(edge) / u64::from(w)) as u32).max(1),
        )
    } else {
        (
            ((u64::from(w) * u64::from(edge) / u64::from(h)) as u32).max(1),
            edge,
        )
    }
}

fn dimensions(w: u32, h: u32) -> Result<(), LoadError> {
    if w == 0 || h == 0 {
        return malformed();
    }
    if w > MAX_DIMENSION || h > MAX_DIMENSION || u64::from(w) * u64::from(h) > MAX_SOURCE_PIXELS {
        return over();
    }
    Ok(())
}
fn be(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn slice(b: &[u8], p: usize, n: usize) -> Result<&[u8], LoadError> {
    b.get(
        p..p.checked_add(n)
            .ok_or(LoadError::Terminal(Terminal::Malformed))?,
    )
    .ok_or(LoadError::Terminal(Terminal::Malformed))
}
fn png_chunks(
    b: &[u8],
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(&[u8]),
) -> Result<Orientation, LoadError> {
    let header = slice(b, 8, 25)?;
    if be(header) != 13 || &header[4..8] != b"IHDR" {
        return malformed();
    }
    dimensions(be(&header[8..]), be(&header[12..]))?;
    if header[16] == 16 {
        return unsupported();
    }
    emit(&b[..8]);
    let mut p = 8;
    let mut first = true;
    let mut orientation = Orientation::NoTransforms;
    for _ in 0..4096 {
        canceled(cancel)?;
        let h = slice(b, p, 8)?;
        let n = be(h) as usize;
        let chunk = slice(
            b,
            p,
            n.checked_add(12)
                .ok_or(LoadError::Terminal(Terminal::Malformed))?,
        )?;
        let kind = &h[4..8];
        let data = &chunk[8..8 + n];
        if first {
            if kind != b"IHDR" || n != 13 {
                return malformed();
            }
            dimensions(be(data), be(&data[4..]))?;
            if data[8] == 16 {
                return unsupported();
            }
            first = false;
        } else if kind == b"IHDR" {
            return malformed();
        }
        match kind {
            b"IHDR" | b"PLTE" | b"tRNS" | b"IDAT" | b"IEND" => emit(chunk),
            b"acTL" | b"fcTL" | b"fdAT" => return unsupported(),
            b"eXIf" => {
                orientation =
                    Orientation::from_exif_chunk(data).unwrap_or(Orientation::NoTransforms);
            }
            _ if kind[0] & 32 == 0 => return unsupported(),
            _ => (), // No text, ICC/decompression or ancillary payload allocation.
        }
        p += chunk.len();
        if kind == b"IEND" {
            if n != 0 || p != b.len() {
                return malformed();
            }
            return Ok(orientation);
        }
    }
    over()
}
fn png<'a>(b: &'a [u8], cancel: &AtomicBool) -> Result<(Cow<'a, [u8]>, Orientation), LoadError> {
    sanitized(b, |emit| png_chunks(b, cancel, emit))
}
fn jpeg(b: &[u8], cancel: &AtomicBool) -> Result<(Vec<u8>, Orientation), LoadError> {
    let mut out = Vec::with_capacity(b.len());
    out.extend_from_slice(&b[..2]);
    let mut p = 2;
    let mut components = None;
    let mut orientation = Orientation::NoTransforms;
    for _ in 0..4096 {
        canceled(cancel)?;
        if slice(b, p, 1)? != [255] {
            return malformed();
        }
        while slice(b, p, 1)? == [255] {
            canceled(cancel)?;
            p += 1;
        }
        let marker = slice(b, p, 1)?[0];
        p += 1;
        let n = u16::from_be_bytes(slice(b, p, 2)?.try_into().unwrap()) as usize;
        if n < 2 {
            return malformed();
        }
        let segment = slice(b, p, n)?;
        let v = &segment[2..];
        match marker {
            0xc0 => {
                if components.is_some() || v.len() < 6 || v[0] != 8 {
                    return unsupported();
                }
                dimensions(
                    u16::from_be_bytes(v[3..5].try_into().unwrap()) as u32,
                    u16::from_be_bytes(v[1..3].try_into().unwrap()) as u32,
                )?;
                let count = v[5] as usize;
                if !matches!(count, 1 | 3) || v.len() != 6 + 3 * count {
                    return unsupported();
                }
                for (i, c) in v[6..].as_chunks::<3>().0.iter().enumerate() {
                    if !(1..=2).contains(&(c[1] >> 4))
                        || !(1..=2).contains(&(c[1] & 15))
                        || c[2] > 3
                    {
                        return unsupported();
                    }
                    if v[6..6 + i * 3]
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .any(|old| old[0] == c[0])
                    {
                        return malformed();
                    }
                }
                components = Some(
                    v[6..]
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|c| c[0])
                        .collect::<Vec<_>>(),
                );
            }
            0xda => {
                let ids = components
                    .as_ref()
                    .ok_or(LoadError::Terminal(Terminal::Malformed))?;
                if v.len() != 1 + 2 * ids.len() + 3 || v[0] as usize != ids.len() {
                    return unsupported();
                }
                if v[v.len() - 3..] != [0, 63, 0] {
                    return unsupported();
                }
                for (c, id) in v[1..1 + 2 * ids.len()].as_chunks::<2>().0.iter().zip(ids) {
                    if c[0] != *id {
                        return unsupported();
                    }
                }
                out.extend_from_slice(&[255, marker]);
                out.extend_from_slice(segment);
                p += n;
                let start = p;
                // Enforce one entropy scan. No hidden later SOF/SOS can select
                // zune's full-image coefficient path or change admitted geometry.
                while p < b.len() {
                    if p & 65535 == 0 {
                        canceled(cancel)?;
                    }
                    if b[p] != 255 {
                        p += 1;
                        continue;
                    }
                    p += 1;
                    while slice(b, p, 1)? == [255] {
                        canceled(cancel)?;
                        p += 1;
                    }
                    let m = slice(b, p, 1)?[0];
                    p += 1;
                    match m {
                        0 | 0xd0..=0xd7 => (),
                        0xd9 => {
                            if p != b.len() {
                                return malformed();
                            }
                            out.extend_from_slice(&b[start..p]);
                            super::jpeg_scan::complete(&out, cancel)?;
                            return Ok((out, orientation));
                        }
                        _ => return unsupported(),
                    }
                }
                return malformed();
            }
            0xe1 => {
                if let Some(exif) = v.strip_prefix(b"Exif\0\0") {
                    orientation =
                        Orientation::from_exif_chunk(exif).unwrap_or(Orientation::NoTransforms);
                }
            }
            0xe2..=0xed | 0xef | 0xfe => (),
            0xe0 | 0xee | 0xc4 | 0xdb | 0xdd => (),
            _ => return unsupported(),
        }
        if matches!(marker, 0xc0 | 0xe0 | 0xee | 0xc4 | 0xdb | 0xdd) {
            out.extend_from_slice(&[255, marker]);
            out.extend_from_slice(segment);
        }
        p += n;
    }
    over()
}
pub(super) enum JpegAdmission {
    Baseline(Orientation),
    Progressive(Box<super::jpeg_progressive::Script>),
}

fn admit_jpeg<'a>(
    b: &'a [u8],
    cancel: &AtomicBool,
) -> Result<(Cow<'a, [u8]>, JpegAdmission), LoadError> {
    if super::jpeg_progressive::detect(b, cancel)? {
        // The selected candidate must still pass the full entropy/work gate.
        let script = super::jpeg_progressive::Script::inspect(b, cancel)?;
        Ok((Cow::Borrowed(b), JpegAdmission::Progressive(Box::new(script))))
    } else {
        let (bytes, orientation) = jpeg(b, cancel)?;
        Ok((Cow::Owned(bytes), JpegAdmission::Baseline(orientation)))
    }
}

/// Keep the JPEG framing result with its exact bytes so decoding can reuse it.
/// Other formats keep their existing allocation-free carrier checks.
pub(super) fn admit_candidate<'a>(
    b: &'a [u8],
    cancel: &AtomicBool,
) -> Result<(Cow<'a, [u8]>, Option<JpegAdmission>), LoadError> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_chunks(b, cancel, &mut |_| ())?;
    } else if b.starts_with(b"\xff\xd8") {
        let (bytes, admission) = admit_jpeg(b, cancel)?;
        return Ok((bytes, Some(admission)));
    } else if b.starts_with(b"BM") {
        bitmap(b)?;
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        static_gif_chunks(b, cancel, &mut |_| ())?;
    } else {
        return unsupported();
    }
    Ok((Cow::Borrowed(b), None))
}

#[cfg(test)]
pub(super) fn preflight(b: &[u8], cancel: &AtomicBool) -> Result<(), LoadError> {
    admit_candidate(b, cancel).map(|_| ())
}

#[cfg(test)]
pub(super) fn thumbnail(
    b: &[u8],
    edge: u32,
    cancel: &AtomicBool,
) -> Result<(u32, u32, Vec<u8>), LoadError> {
    canceled(cancel)?;
    if b.len() > MAX_ENCODED_BYTES {
        return over();
    }
    if edge == 0 || edge > MAX_CARD_EDGE {
        return Err(LoadError::InvalidRequest);
    }
    let (bytes, admission) = if b.starts_with(b"\xff\xd8") {
        let (bytes, admission) = admit_jpeg(b, cancel)?;
        (bytes, Some(admission))
    } else {
        (Cow::Borrowed(b), None)
    };
    thumbnail_with_work(
        &bytes,
        admission.as_ref(),
        edge,
        cancel,
        &mut super::jpeg_progressive::Work::default(),
    )
}
pub(super) fn thumbnail_with_work(
    b: &[u8],
    jpeg: Option<&JpegAdmission>,
    edge: u32,
    cancel: &AtomicBool,
    work: &mut super::jpeg_progressive::Work,
) -> Result<(u32, u32, Vec<u8>), LoadError> {
    canceled(cancel)?;
    if b.len() > MAX_ENCODED_BYTES {
        return over();
    }
    if edge == 0 || edge > MAX_CARD_EDGE {
        return Err(LoadError::InvalidRequest);
    }
    let (pixels, w, h, color, orientation) = if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (safe, orientation) = png(b, cancel)?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_DIMENSION);
        limits.max_image_height = Some(MAX_DIMENSION);
        // Decoder scratch excludes our separately charged full output buffer.
        limits.max_alloc = Some(4 * 1024 * 1024);
        let decoder = image::codecs::png::PngDecoder::with_limits(Cursor::new(&safe), limits)
            .map_err(image_error)?;
        let (w, h) = decoder.dimensions();
        dimensions(w, h)?;
        let color = decoder.color_type();
        if !matches!(
            color,
            ColorType::L8 | ColorType::La8 | ColorType::Rgb8 | ColorType::Rgba8
        ) {
            return unsupported();
        }
        let n = decoder.total_bytes();
        if n > MAX_SOURCE_PIXELS * 4 {
            return over();
        }
        checkpoint(cancel, 2)?;
        let mut pixels = vec![0; n as usize];
        decoder.read_image(&mut pixels).map_err(image_error)?;
        (pixels, w, h, color, orientation)
    } else if let Some(jpeg) = jpeg {
        let (safe, orientation) = match jpeg {
            JpegAdmission::Baseline(orientation) => (Cow::Borrowed(b), *orientation),
            JpegAdmission::Progressive(script) => {
                script.verify(b, cancel, work)?;
                (Cow::Owned(script.sanitize(b, cancel)?), script.orientation)
            }
        };
        let options = zune_core::options::DecoderOptions::default()
            .set_strict_mode(true)
            .set_max_width(MAX_DIMENSION as usize)
            .set_max_height(MAX_DIMENSION as usize)
            .jpeg_set_max_scans(64)
            .jpeg_set_out_colorspace(zune_core::colorspace::ColorSpace::RGB);
        checkpoint(cancel, 6)?;
        let mut decoder = zune_jpeg::JpegDecoder::new_with_options(
            zune_core::bytestream::ZCursor::new(&safe),
            options,
        );
        let headers = decoder.decode_headers();
        canceled(cancel)?;
        headers.map_err(|_| LoadError::Terminal(Terminal::Malformed))?;
        let info = decoder
            .info()
            .ok_or(LoadError::Terminal(Terminal::Malformed))?;
        let (w, h) = (u32::from(info.width), u32::from(info.height));
        dimensions(w, h)?;
        if let JpegAdmission::Progressive(script) = jpeg
            && (w as usize, h as usize) != (script.width, script.height)
        {
            return malformed();
        }
        let n = decoder
            .output_buffer_size()
            .ok_or(LoadError::Terminal(Terminal::OverBudget))?;
        if n != w as usize * h as usize * 3 {
            return unsupported();
        }
        checkpoint(cancel, 2)?;
        let mut pixels = vec![0; n];
        checkpoint(cancel, 7)?;
        // One bounded synchronous segment. Cancellation is deferred; retain the
        // original owner/lease/buffers until return, including failed decode.
        let decoded = decoder.decode_into(&mut pixels);
        checkpoint(cancel, 8)?;
        decoded.map_err(|_| LoadError::Terminal(Terminal::Malformed))?;
        (pixels, w, h, ColorType::Rgb8, orientation)
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return gif_thumbnail(b, edge, cancel);
    } else if b.starts_with(b"BM") {
        bitmap(b)?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_DIMENSION);
        limits.max_image_height = Some(MAX_DIMENSION);
        limits.max_alloc = Some(MAX_SOURCE_PIXELS * 4);
        let mut decoder =
            image::codecs::bmp::BmpDecoder::new(Cursor::new(b)).map_err(image_error)?;
        decoder.set_limits(limits).map_err(image_error)?;
        let (w, h) = decoder.dimensions();
        dimensions(w, h)?;
        let color = decoder.color_type();
        if !matches!(color, ColorType::Rgb8 | ColorType::Rgba8) {
            return unsupported();
        }
        let n = decoder.total_bytes();
        if n > MAX_SOURCE_PIXELS * 4 {
            return over();
        }
        checkpoint(cancel, 2)?;
        let mut pixels = vec![0; n as usize];
        decoder.read_image(&mut pixels).map_err(image_error)?;
        (pixels, w, h, color, Orientation::NoTransforms)
    } else {
        return unsupported();
    };
    checkpoint(cancel, 3)?;
    // Keep the decoder's RGBA allocation when no resampling or orientation is
    // required. It becomes the retained thumbnail instead of making a copy.
    if color == ColorType::Rgba8
        && orientation == Orientation::NoTransforms
        && w <= edge
        && h <= edge
    {
        canceled(cancel)?;
        return Ok((w, h, pixels));
    }
    if color == ColorType::Rgb8 && orientation == Orientation::NoTransforms {
        let rgb = pixels.as_chunks::<3>().0;
        return sample_area::<true>(w, h, edge, cancel, |x, y| {
            let [r, g, b] = rgb[(y * w + x) as usize];
            [r, g, b, 255]
        });
    }
    let swaps = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let (ow, oh) = if swaps { (h, w) } else { (w, h) };
    let channels = color.bytes_per_pixel() as usize;
    sample_area::<false>(ow, oh, edge, cancel, |ox, oy| {
        let (sx, sy) = match orientation {
            Orientation::NoTransforms => (ox, oy),
            Orientation::FlipHorizontal => (w - 1 - ox, oy),
            Orientation::Rotate180 => (w - 1 - ox, h - 1 - oy),
            Orientation::FlipVertical => (ox, h - 1 - oy),
            Orientation::Rotate90 => (oy, h - 1 - ox),
            Orientation::Rotate270 => (w - 1 - oy, ox),
            Orientation::Rotate90FlipH => (oy, ox),
            Orientation::Rotate270FlipH => (w - 1 - oy, h - 1 - ox),
        };
        let i = (sy as usize * w as usize + sx as usize) * channels;
        let v = &pixels[i..i + channels];
        match color {
            ColorType::L8 => [v[0], v[0], v[0], 255],
            ColorType::La8 => [v[0], v[0], v[0], v[1]],
            ColorType::Rgb8 => [v[0], v[1], v[2], 255],
            _ => [v[0], v[1], v[2], v[3]],
        }
    })
}
fn image_error(e: image::ImageError) -> LoadError {
    LoadError::Terminal(match e {
        image::ImageError::Limits(_) => Terminal::OverBudget,
        image::ImageError::Unsupported(_) => Terminal::Unsupported,
        _ => Terminal::Malformed,
    })
}

#[cfg(test)]
#[path = "../../../dev/tests/artwork_decode_memory.rs"]
mod memory_tests;

#[cfg(test)]
#[path = "../../../dev/tests/artwork_resampling.rs"]
mod resampling_tests;
