// GPL-3.0-only. Real host retirement + opt-in candidate DLL, no endpoint.
use super::*;
use std::ptr;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    thread::JoinHandle,
};
use windows_sys::Win32::System::{LibraryLoader::*, Threading::*};
type Verify = unsafe extern "C" fn(u32, u64, u64, u64, u32, *mut u64, u32) -> u32;
#[derive(Clone,Copy)]
struct Candidate {
    api: abi::Api,
    capabilities: abi::Capabilities,
    verify: Verify,
}
fn candidate() -> Candidate {
    let stage = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_RUNTIME").unwrap());
    let graph_path =
        std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_VERIFY_GRAPH").unwrap());
    let graph: kouphonic_ffmpeg_host::Manifest =
        serde_json::from_slice(&std::fs::read(graph_path).unwrap()).unwrap();
    assert_eq!(graph.nodes.len(), 4);
    kouphonic_ffmpeg_host::graph(&graph).unwrap();
    for node in &graph.nodes {
        let bytes = std::fs::read(stage.join(&node.name)).unwrap();
        assert_eq!(bytes.len() as u64, node.bytes);
        assert_eq!(kouphonic_ffmpeg_host::hash(&bytes).unwrap(), node.sha256);
    }
    use std::os::windows::ffi::OsStrExt;
    let path = stage.join("kouphonic_ffmpeg_adapter.dll");
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let module = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    assert!(!module.is_null());
    // Match production's process-lifetime module pin. No unload after a failed
    // close; the original runner joins this process at its normal exit.
    let entry: abi::GetApi = unsafe {
        std::mem::transmute(GetProcAddress(module, c"kp_ffmpeg_get_api".as_ptr().cast()).unwrap())
    };
    let verify: Verify = unsafe {
        std::mem::transmute(GetProcAddress(module, c"kp_s1a_verify_indexes_v1".as_ptr().cast()).unwrap())
    };
    let mut api = abi::Api::default();
    assert_eq!(
        unsafe { entry(2, size_of::<abi::Api>() as u32, &mut api) },
        abi::OK
    );
    assert!(api.complete());
    let mut capabilities = abi::Capabilities {
        size: size_of::<abi::Capabilities>() as u32,
        ..Default::default()
    };
    assert_eq!(
        unsafe { api.capabilities.unwrap()(&mut capabilities) },
        abi::OK
    );
    assert_eq!(capabilities.production_codecs, 31);
    for node in &graph.nodes {
        let name: Vec<_> = node.name.encode_utf16().chain(Some(0)).collect();
        let handle = unsafe { GetModuleHandleW(name.as_ptr()) };
        assert!(!handle.is_null());
        let mut path = [0u16; 32768];
        let n =
            unsafe { GetModuleFileNameW(handle, path.as_mut_ptr(), path.len() as u32) } as usize;
        use std::os::windows::ffi::OsStringExt;
        let actual = std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..n]));
        assert_eq!(
            actual.canonicalize().unwrap(),
            stage.join(&node.name).canonicalize().unwrap()
        );
        println!(
            "S1A_CLOSEOUT_LOADED {} {} {}",
            node.name,
            node.sha256,
            actual.display()
        );
    }
    Candidate {
        api,
        capabilities,
        verify,
    }
}
fn opening(
    c: &Candidate,
    gate: &'static native_reservation::Gate,
    path: &std::path::Path,
) -> (Opening, std::sync::Weak<std::fs::File>) {
    let observation = import_source::identify(path).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    let weak = Arc::downgrade(&file);
    let path_bytes = observation.path.capacity()
        + observation.path_bytes.capacity()
        + observation.path_key.capacity();
    let resources = native_reservation::Reservation::for_geometry_control(
        gate,
        native_reservation::Kind::Mp4,
        native_reservation::HostLayout {
            callback_box_bytes: size_of::<Callback>(),
            source_owned_path_bytes: path_bytes,
        },
        native_reservation::OwnerGeometry::s1_format_url_r1(),
    )
    .unwrap();
    let runtime = Arc::new(OptionalRuntime {
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,
        api: Some(c.api),
        capabilities: c.capabilities,
        set_id: "Selected FLAC FramePool ownership explicit verification fixture".into(),
        unavailable: String::new(),
        poisoned: AtomicBool::new(false),
        header_policy: None,
    });
    let mut opening = Opening {
        runtime: runtime.clone(),
        api: c.api,
        id: 0,
        callback: Some(Box::new(Callback {
            source: io::FileSource::new(file, observation, None).unwrap(),
            cancel: decode::Cancellation::default(),
            origin: Default::default(),
            adts_capture: None,
            pce_capture: None,
            fault: None,
            resources: Some(resources),
        })),
    };
    opening
        .callback
        .as_mut()
        .unwrap()
        .resources()
        .unwrap()
        .callback_allocated()
        .unwrap();
    let source = abi::Source {
        size: size_of::<abi::Source>() as u32,
        flags: 0,
        context: (&mut **opening.callback.as_mut().unwrap() as *mut Callback).cast(),
        read_at: Some(read_at),
        length: opening.callback.as_ref().unwrap().source.observation.size,
    };
    assert_eq!(
        unsafe { c.api.open.unwrap()(&source, abi::MP4, &mut opening.id) },
        abi::OK
    );
    let id = opening.id;
    opening
        .callback
        .as_mut()
        .unwrap()
        .resources()
        .unwrap()
        .native_opened(id)
        .unwrap();
    opening
        .callback
        .as_mut()
        .unwrap()
        .resources()
        .unwrap()
        .begin_initialization()
        .unwrap();
    (opening,weak)
}

fn stats(c:&Candidate,id:u64)->[u64;64]{let mut a=[0;64];assert_eq!(unsafe{(c.verify)(0,id,0,0,0,a.as_mut_ptr(),64)},abi::OK);assert_eq!(&a[..3],&[1,64,id]);a}
struct Held{entered:OwnedHandle,release:OwnedHandle,worker:Option<JoinHandle<(u32,Result<()>)>>,verify:Verify,id:u64}
impl Held{
 fn new(c:Candidate,mut o:Opening,op:u32,kind:u32,role:u32,refused:bool)->Self{
  let entered=unsafe{CreateEventW(ptr::null(),1,0,ptr::null())};let release=unsafe{CreateEventW(ptr::null(),1,0,ptr::null())};assert!(!entered.is_null()&&!release.is_null());let entered=unsafe{OwnedHandle::from_raw_handle(entered)};let release=unsafe{OwnedHandle::from_raw_handle(release)};let id=o.id;
  let fixture=Self{entered,release,worker:None,verify:c.verify,id};let flags=op|(kind<<8)|(role<<16)|if refused{1<<24}else{0};assert_eq!(unsafe{(c.verify)(1,id,fixture.entered.as_raw_handle()as usize as u64,fixture.release.as_raw_handle()as usize as u64,flags,ptr::null_mut(),0)},abi::OK);
  let mut fixture=fixture;fixture.worker=Some(std::thread::spawn(move||{let mut i=abi::StreamInfo{size:size_of::<abi::StreamInfo>()as u32,..Default::default()};let mut s=abi::Spec{size:size_of::<abi::Spec>()as u32,..Default::default()};let init=unsafe{c.api.stream_info.unwrap()(id,&mut i,&mut s)};
   if init!=abi::OK{let mut data=[0f64;32];let mut p=abi::Pcm{size:size_of::<abi::Pcm>()as u32,reserved:abi::F64,data:data.as_mut_ptr().cast(),capacity_bytes:256,frames:77,representation:0,start_frame:0};assert_eq!(unsafe{c.api.read.unwrap()(id,&mut p,&mut s)},abi::POISONED);assert_eq!(p.frames,0,"public ABI resets caller's nonzero output on sticky header fault");}
   let result=o.close();drop(o);(init,result)}));fixture
 }
 fn wait(&self){assert_eq!(unsafe{WaitForSingleObject(self.entered.as_raw_handle(),10000)},0);}
 fn finish(mut self)->(u32,Result<()>){unsafe{SetEvent(self.release.as_raw_handle());}self.worker.take().unwrap().join().unwrap()}
}
impl Drop for Held{fn drop(&mut self){unsafe{SetEvent(self.release.as_raw_handle());}if let Some(worker)=self.worker.take(){let _=worker.join();}unsafe{(self.verify)(2,self.id,0,0,0,ptr::null_mut(),0);}}}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn mov_index_host_actual_header_and_two_phase_close_keep_original_source_token_until_join(){
 let c=candidate();let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());let path=root.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/aac-mp4.m4a");
 let fence=std::env::var("KOUPHONIC_INDEX_TEST_FENCE").unwrap_or_else(|_|"header".into());let selected=match fence.as_str(){"header"=>(10,1,3),"ranges"=>(10,3,1),"sc"=>(4,0,0),_=>panic!("Unknown index fence")};for(op,k,r)in[selected]{for refused in[false,true]{let gate=Box::leak(Box::new(native_reservation::Gate::new()));let(o,weak)=opening(&c,gate,&path);let id=o.id;let serial=gate.snapshot().unwrap().serial;let q=gate.snapshot().unwrap().quote;assert_eq!(q.adapter_mov_index_grant_bytes_v1,Some(838860800));assert_eq!(q.adapter_process_static_bytes,110504);assert_eq!(stats(&c,id)[3],0,"arm after public open but before lazy header");let held=Held::new(c,o,op,k,r,refused);held.wait();let at=stats(&c,id);assert_eq!(&at[52..54],&current_host_physical_geometry());assert_eq!(&at[47..49],&[106984,110504]);assert_eq!(at[20],1);assert_eq!(at[21],0);assert_eq!(at[6],1);assert!(weak.upgrade().is_some());let phase=gate.snapshot().unwrap().phase;if r==3{assert_eq!(phase,native_reservation::Phase::Initializing);assert_eq!(at[12]!=0,true);assert_eq!(at[19],2);assert!(at[25]>=2);}else{assert_eq!(phase,native_reservation::Phase::Closing);if op==4{assert_eq!(at[7],0);assert_eq!(at[8],1);assert_eq!(at[3],0,"contents and FFStream index retired before actual SC death credit");}}
  let(init,result)=held.finish();let after=stats(&c,id);if refused{assert!(result.is_err());assert_eq!(init,if r==3{abi::POISONED}else{abi::OK});assert!(weak.upgrade().is_some());assert_eq!(gate.snapshot().unwrap().serial,serial);assert_eq!(gate.snapshot().unwrap().phase,native_reservation::Phase::Poisoned);if op==4{assert_eq!(after[3],0);assert_eq!(after[9],1);}else{assert_eq!(after[4],1);}assert_eq!(unsafe{c.api.close.unwrap()(id)},abi::POISONED);assert_eq!(stats(&c,id),after);}else{result.unwrap();assert_eq!(init,abi::OK);assert!(weak.upgrade().is_none());assert!(gate.snapshot().is_none());assert_eq!(&after[3..6],&[0,0,0]);assert_eq!(&after[6..10],&[1,1,0,0]);}println!("INDEX_HOST op={op} kind={k} role={r} refused={refused} original_worker_joined=true original_File_and_token_fenced=true pre_header_arm_no_fake_generation=true actual_physical_fence=true");
 }}
}

// Normal-product witness rows and cfg(test) root totals have separate build identities.
fn current_host_physical_geometry() -> [u64; 2] {
    let test=crate::application::Application::eq_requested_resource_accounting();
    assert_eq!(test["layout_graph"],"test");
    let path=std::env::var_os("KOUPHONIC_NORMAL91_LAYOUT").expect("Frozen normal91 anchor path");
    let normal:serde_json::Value=serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(normal["application"]["layout_graph"],"normal");
    let gate=std::mem::size_of::<native_reservation::Gate>() as u64;
    assert_eq!(normal["optional_native_owner"]["static_ledger_bytes"],gate);
    let witness=[gate,normal["application"]["root_used_bytes"].as_u64().unwrap()];
    assert_eq!(witness,[1072,121249]);
    println!("PHYSICAL_HOST_LAYOUT {}",serde_json::json!({"test":test,"normal":normal["application"],"test_gate":gate}));
    witness
}
