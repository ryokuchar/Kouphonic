use super::metadata::artwork::{
    CopyReservation, Core, DisplayTarget, PresentationCapacity, PublicationPin, Thumbnail,
};
use std::{ffi::c_void, sync::Arc};
use windows::{
    Storage::Streams::{
        IRandomAccessStream, IRandomAccessStreamReferenceStatics, RandomAccessStreamReference,
    },
    Win32::{
        Foundation::{E_OUTOFMEMORY, STG_E_ACCESSDENIED},
        System::{
            Com::{
                ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC,
                STREAM_SEEK,
            },
            WinRT::{BSOS_DEFAULT, CreateRandomAccessStreamOverStream},
        },
        UI::Shell::SHCreateMemStream,
    },
};
use windows_core::{HRESULT, Interface, Ref, Result, implement};

pub const EDGE: u32 = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverKey {
    pub target: Arc<DisplayTarget>,
    pub generation: u64,
}

pub struct Cover {
    pub key: CoverKey,
    bytes: Vec<u8>,
    charge: Arc<CopyReservation>,
    _pin: PublicationPin,
}

impl Cover {
    pub fn encode(
        key: CoverKey,
        core: &mut Core,
        image: &Thumbnail,
        pin: PublicationPin,
    ) -> std::result::Result<Option<Self>, PresentationCapacity> {
        if image.width().max(image.height()) > EDGE {
            return Ok(None);
        }
        // A 32-bit BMP has a 122-byte header and four bytes per pixel.
        // Charge both the encoded bytes and the Windows stream's copy before encoding.
        let size = image.rgba().len() + 122;
        let Some(charge) = core.reserve_presentation(image, size * 2) else {
            return Err(core.card_presentation_capacity(size * 2));
        };
        let charge = Arc::new(charge);
        let mut bytes = Vec::new();
        if bytes.try_reserve_exact(size).is_err() {
            return Ok(None);
        }
        if image::codecs::bmp::BmpEncoder::new(&mut bytes)
            .encode(
                image.rgba(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )
            .is_err()
        {
            return Ok(None);
        }
        Ok(Some(Self {
            key,
            bytes,
            charge,
            _pin: pin,
        }))
    }

    pub(super) fn stream_reference(&self) -> Result<RandomAccessStreamReference> {
        stream_reference(&self.bytes, self.charge.clone())
    }
}

pub(super) fn stream_reference(
    bytes: &[u8],
    charge: Arc<CopyReservation>,
) -> Result<RandomAccessStreamReference> {
    // SHCreateMemStream copies the finite BMP and supports cloning its backing.
    let stream = unsafe { SHCreateMemStream(Some(bytes)) }.ok_or(E_OUTOFMEMORY)?;
    let stream: IStream = ThumbnailStream { stream, charge }.into();
    let stream: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT)? };
    // Keep the factory in the caller's live apartment. The projected static
    // method can reuse a factory after the apartment that acquired it has closed.
    let factory = windows_core::factory::<
        RandomAccessStreamReference,
        IRandomAccessStreamReferenceStatics,
    >()?;
    let mut reference = std::ptr::null_mut();
    // The typed factory and stream are retained through the call. Its successful
    // ABI result transfers one reference to the Rust wrapper.
    unsafe {
        (factory.vtable().CreateFromStream)(factory.as_raw(), stream.as_raw(), &mut reference)
            .and_then(|| windows_core::Type::from_abi(reference))
    }
}

/// Keep the artwork budget charged through the final Windows stream/clone release.
#[implement(IStream)]
struct ThumbnailStream {
    stream: IStream,
    charge: Arc<CopyReservation>,
}

impl ISequentialStream_Impl for ThumbnailStream_Impl {
    fn Read(&self, buffer: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        unsafe { self.stream.Read(buffer, count, Some(read)) }
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for ThumbnailStream_Impl {
    fn Seek(&self, offset: i64, origin: STREAM_SEEK, position: *mut u64) -> Result<()> {
        unsafe { self.stream.Seek(offset, origin, Some(position)) }
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        STG_E_ACCESSDENIED.ok()
    }

    fn CopyTo(
        &self,
        target: Ref<IStream>,
        count: u64,
        read: *mut u64,
        written: *mut u64,
    ) -> Result<()> {
        unsafe {
            self.stream
                .CopyTo(target.ok()?, count, Some(read), Some(written))
        }
    }

    fn Commit(&self, flags: &STGC) -> Result<()> {
        unsafe { self.stream.Commit(*flags) }
    }

    fn Revert(&self) -> Result<()> {
        unsafe { self.stream.Revert() }
    }

    fn LockRegion(&self, offset: u64, count: u64, kind: &LOCKTYPE) -> Result<()> {
        unsafe { self.stream.LockRegion(offset, count, *kind) }
    }

    fn UnlockRegion(&self, offset: u64, count: u64, kind: u32) -> Result<()> {
        unsafe { self.stream.UnlockRegion(offset, count, kind) }
    }

    fn Stat(&self, info: *mut STATSTG, flags: &STATFLAG) -> Result<()> {
        unsafe { self.stream.Stat(info, *flags) }
    }

    fn Clone(&self) -> Result<IStream> {
        let stream = unsafe { IStream::Clone(&self.stream)? };
        Ok(ThumbnailStream {
            stream,
            charge: self.charge.clone(),
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        Storage::Streams::{Buffer, DataReader, InputStreamOptions},
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    };

    #[test]
    fn windows_can_read_the_thumbnail_and_keeps_its_charge() {
        std::thread::spawn(|| {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
            let mut core = Core::new();
            let mut bmp = Vec::new();
            image::codecs::bmp::BmpEncoder::new(&mut bmp)
                .encode(&[1, 2, 3, 255], 1, 1, image::ExtendedColorType::Rgba8)
                .unwrap();
            let charge = Arc::new(core.reserve_bridge_metadata(bmp.len() * 2).unwrap());
            let reference = stream_reference(&bmp, charge).unwrap();
            let stream = reference.OpenReadAsync().unwrap().join().unwrap();
            drop(reference);
            assert_ne!(core.usage().retained, 0);
            let buffer = Buffer::Create(bmp.len() as u32).unwrap();
            let buffer = stream
                .ReadAsync(&buffer, bmp.len() as u32, InputStreamOptions::None)
                .unwrap()
                .join()
                .unwrap();
            let mut observed = vec![0; bmp.len()];
            DataReader::FromBuffer(&buffer)
                .unwrap()
                .ReadBytes(&mut observed)
                .unwrap();
            assert_eq!(observed, bmp);
            drop(stream);
            drop(buffer);
            assert_eq!(core.usage().retained, 0);
            unsafe { RoUninitialize() };
        })
        .join()
        .unwrap();
    }
}
