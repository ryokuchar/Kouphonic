//! Explicit structural intents and observations of actual application events.
//! No positive native/numerical/resource/Applied constructor is exposed here.
use crate::{eq_contract as c,playback::{device as d,session as s}};
pub use crate::{pcm, playback, settings};
#[path = "application_native_output.rs"]
pub mod output;
fn output_close_error() -> Option<playback::typed_transport::Error> { None }
/// Original Application/SQL/settings/compiler/engine owners, synthetic output.
pub fn start_coordinator(paths: crate::storage::AppPaths, trace: std::sync::Arc<output::Trace>) -> std::io::Result<crate::application::Application> {
    crate::application::Application::spawn_with_factory(paths, move |engine, request| {
        let trace = trace.clone();
        d::DevicePlayback::with_output_factory(engine, request.endpoint, Box::new(move |_,generation| {
            Ok((crate::platform::output_events::Factory::wrap(output::Factory { trace: trace.clone(), generation }), output::signals()))
        }))
    })
}
pub fn capture(bypassed:bool,revision:u64)->(c::EqProfile,c::ProcessingIntent){
 let mut document=c::EqDocument::default();document.revision=c::DocumentRevision::new(revision).unwrap();document.processing_bypassed=bypassed;
 let mut profile=document.profiles.as_slice()[0].clone();profile.revision=c::ProfileRevision::new(revision).unwrap();
 profile.rg_mode=if bypassed{c::ReplayGainMode::Track}else{c::ReplayGainMode::Disabled};
 profile.preamp_applied_db=c::PreampDb::new(6.0).unwrap();
 profile.preamp_without_db=c::PreampDb::new(if bypassed{6.0}else{0.0}).unwrap();profile.enabled=bypassed;
 document.profiles=c::BoundedVec::new(vec![profile.clone()]).unwrap();
 let intent=c::ProcessingIntent::capture(&document,c::DspRevision::new(revision).unwrap()).unwrap();
 assert!(intent.is_source_independent_passthrough(&profile));(profile,intent)
}
/// Read-only checks of a capability returned by the original native probe.
/// No capability constructor or field is exposed to diagnostic callers.
pub struct SeekObservation { client: std::sync::Arc<s::probe::Client>, facts: crate::metadata::technical::Facts, qualification: s::probe::Qualification }
impl SeekObservation {
 pub fn assert_closed(&self){assert!(!self.client.accepts_seek(&self.qualification,&self.facts));}
}
pub fn observe_seek(client:std::sync::Arc<s::probe::Client>,source:&crate::worker::LibrarySource)->SeekObservation{
 let observed=crate::import_source::identify(&source.path).unwrap();
 let qualification=client.qualify_seek(&observed,&std::sync::atomic::AtomicBool::new(false)).unwrap();
 assert!(client.accepts_seek(&qualification,&source.technical));
 let mut changed=source.technical.as_ref().clone();changed.modified_ns=changed.modified_ns.wrapping_add(1);
 assert!(!client.accepts_seek(&qualification,&changed));
 let(foreign,server)=s::probe::channel(output::signals().decoder);
 assert!(!foreign.accepts_seek(&qualification,&source.technical));drop(server);
 assert!(matches!(client.qualify_seek(&observed,&std::sync::atomic::AtomicBool::new(true)),Err(crate::metadata::technical::ProbeError::Canceled)));
 SeekObservation{client,facts:source.technical.as_ref().clone(),qualification}
}
pub fn enable<O:s::OutputFactory>(p:&d::DevicePlayback<O>){p.enable_eq_lifecycle().unwrap();}
pub struct Observer{lane:Option<crate::playback::typed_transport::dsp::Port>,profile:c::EqProfile,intent:c::ProcessingIntent,pub writes:usize,identity:Option<crate::pcm::Identity>}
impl Observer{
pub fn new(profile:c::EqProfile,intent:c::ProcessingIntent)->Self{Self{lane:None,profile,intent,writes:0,identity:None}}
pub fn observe<O:s::OutputFactory>(&mut self,p:&d::DevicePlayback<O>,q:i16)->usize{
 if self.lane.is_none(){if let Some(lane)=p.take_dsp_lane(){self.lane=Some(lane.unwrap());}}
 let profile=&self.profile;
 let mut ready_count=0;
 while let Some(event)=p.take_eq_event(){
  if let d::EqPlaybackEventKind::Ready{ready,..}=event.kind(){
   let facts=ready.dsp_facts.as_ref().expect("Actual original source facts");assert!(!facts.seek_supported);
   let header=facts.inspection_header.as_ref().expect("Actual current header proof");let policy=facts.expected_runtime_policy.unwrap();assert_eq!(policy.policy_revision.get(),1001);assert_eq!(header.output_gain_q78,q);
   let captured=&facts.loudness.as_ref().expect("Original captured library loudness").captured;
   assert!(header.qualifies(&captured.source,policy,q));
   let mut disabled=profile.clone();disabled.rg_mode=c::ReplayGainMode::Disabled;disabled.preamp_without_db=c::PreampDb::new(0.0).unwrap();let gain=facts.resolve_gain(&disabled).unwrap();assert_eq!(gain.availability,c::GainAvailability::Disabled);assert!(gain.selected.is_none());assert_eq!(gain.requested_db,0.0);
   // Current actual header joins the independently captured R128 tag. Target
   // correction is additional host gain; mandatory header is never re-added.
   let mut r128=disabled.clone();r128.rg_mode=c::ReplayGainMode::Track;r128.target_loudness=c::TargetLoudness::Minus23Lufs;r128.preamp_applied_db=c::PreampDb::new(0.0).unwrap();
   let resolved=facts.resolve_gain(&r128).unwrap();assert!(matches!(resolved.selected,Some(c::SelectedGain{scheme:c::GainScheme::R128,..})));assert_eq!(resolved.requested_db,0.0);
   r128.target_loudness=c::TargetLoudness::Minus18Lufs;assert_eq!(facts.resolve_gain(&r128).unwrap().requested_db,5.0);
   let mut wrong=policy;wrong.decoder_policy_sha256[0]^=1;
   assert!(crate::metadata::loudness::resolve_gain(&r128,captured,Some(header),Some(wrong)).selected.is_none());
   assert!(crate::metadata::loudness::resolve_gain(&r128,captured,None,Some(policy)).selected.is_none());
   let mut foreign=header.clone();foreign.source.modified_ns=foreign.source.modified_ns.wrapping_add(1);assert!(crate::metadata::loudness::resolve_gain(&r128,captured,Some(&foreign),Some(policy)).selected.is_none());
   let mut wrong_header=header.clone();wrong_header.output_gain_q78=q.wrapping_add(1);assert!(crate::metadata::loudness::resolve_gain(&r128,captured,Some(&wrong_header),Some(policy)).selected.is_none());
   let worker=ready.incarnation.expect("Original initialized worker binding");
   assert!(worker.matches(ready.conversion.unwrap()));
   let stamp=self.intent.stamp();let key=c::DspKey{token:c::OperationToken::new(ready.identity.output_epoch).unwrap(),document_revision:stamp.document,profile_id:profile.id,profile_revision:profile.revision,dsp_revision:stamp.revision,identity:ready.identity,source:captured.source.clone(),metadata_revision:captured.metadata_revision,header_policy:Some(policy),rate:ready.decision.wire.tuple().rate(),layout:ready.decision.wire.tuple().layout(),precision:ready.decision.processing_precision};
   let key=c::ProcessingDescriptorKey::new(key,self.intent,worker.representation(),worker.source_binding()).unwrap();
   let prepared=if self.intent.bypassed(){crate::playback::typed_transport::dsp::ProcessingPrepared::bypassed(key)}else{crate::playback::typed_transport::dsp::ProcessingPrepared::neutral(key,c::PassthroughIntent::new(stamp,profile).unwrap())}.unwrap();
   let lane=self.lane.as_mut().expect("Original output processing lane");lane.desire_processing(self.intent).unwrap();assert!(lane.submit_processing(prepared).is_ok());
   self.identity=Some(ready.identity);ready_count+=1;
  }
  p.ack_eq_event(event.key()).unwrap();
 }
 if let Some(lane)=self.lane.as_mut(){
  while let Some(write)=lane.take_processing_reply(){assert_eq!(write.intent(),self.intent);assert_eq!(Some(write.content().identity()),self.identity);assert_eq!(write.phase().target(),if self.intent.bypassed(){c::ProcessingMode::Bypassed}else{c::ProcessingMode::ScalarOnly});assert!(write.content().content_output().frames>0);self.writes+=1;}
  while let Some(retired)=lane.take_processing_return(){drop(retired);}
 }
 assert!(p.eq_lifecycle_error().is_none());ready_count
}
}
