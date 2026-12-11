//! Original host structural preparation using a graph-owned C source boundary.
use super::*;
pub struct PreparationRuntime{installation:kouphonic_ffmpeg_host::source_boundary::SourceInstallation,runtime:Arc<OptionalRuntime>}
impl PreparationRuntime{
 #[cfg(feature="external-startup-verification")]
 pub unsafe fn initialize_candidate()->std::result::Result<Arc<Self>,String>{
  let installation=unsafe{kouphonic_ffmpeg_host::candidate::initialize()}?;
  Ok(Arc::new(Self{installation,runtime:OptionalRuntime::unavailable("Structural source preparation only; ordinary playback remains gated")}))
 }
 pub fn set_id(&self)->&str{self.installation.set_id()}
 pub fn origins(&self)->&[std::path::PathBuf]{self.installation.origins()}
 pub fn ordinary_available(&self)->bool{self.runtime.available()}
 pub(super) fn open(self:&Arc<Self>,observation:IdentifiedSource,cancel:decode::Cancellation)->Result<SourcePreparation>{
  self.runtime.safe_admission()?;
  let file=Arc::new(import_source::open_verified_overlapped(&observation).map_err(io_error)?);
  let source=io::FileSource::new(file,observation,None).map_err(io_error)?;
  let api=self.installation.api();let mut opening=Opening::allocate(self.runtime.clone(),api,source,cancel,None,None,native_reservation::Kind::Ogg)?;
  let source=opening.original_source();let status=unsafe{api.open.unwrap()(&source,abi::AUTO,&mut opening.id)};
  if status!=abi::OK{return Err(failure(transport::SourceFault::Internal,Cause::Backend,format_args!("Source preparation open failed: {status}")));}
  let id=opening.id;opening.callback.as_mut().unwrap().resources()?.native_opened(id).map_err(reservation_error)?;opening.callback.as_mut().unwrap().resources()?.begin_initialization().map_err(reservation_error)?;
  Ok(SourcePreparation{boundary:self.clone(),opening,source,facts:None})
 }
}
pub(super) struct SourcePreparation{boundary:Arc<PreparationRuntime>,opening:Opening,source:abi::Source,facts:Option<abi::SourcePreflightV1>}
impl SourcePreparation{
 pub fn preflight(&mut self)->std::result::Result<abi::SourcePreflightV1,u32>{
  let mut out=abi::SourcePreflightV1::default();let status=unsafe{self.boundary.installation.preflight(self.opening.id,&self.source,&mut out)};
  if status!=abi::OK{return Err(status);}
  if out.size!=72||out.version!=1||out.source_id!=self.opening.id||out.container!=abi::OGG||out.flags!=abi::PREFLIGHT_HEADER_ONLY||out.reserved!=0||out.channels==0||out.channels>8||out.pre_skip>65535||i16::try_from(out.header_gain_q8).is_err()||out.id_page_bytes==0||out.id_page_bytes>self.source.length||out.header_read_bytes<out.id_page_bytes||out.header_read_bytes>256*1024||out.header_requests==0||out.header_requests>65536||out.scratch_request_bytes!=32768{return Err(abi::POISONED);}
  if self.facts.is_some_and(|old|old!=out){return Err(abi::POISONED);}self.facts=Some(out);Ok(out)
 }
 pub fn close(&mut self)->Result<()>{self.opening.close()}
}
#[cfg(feature="external-startup-verification")]
#[path="preparation/diagnostic.rs"]
pub(crate) mod diagnostic;
