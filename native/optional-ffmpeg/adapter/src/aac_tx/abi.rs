// GPL-3.0-only. Implemented private ABI2 scalar carriers in the isolated packet.
#![allow(dead_code)]
use std::ffi::c_void;
pub type CommonCallback=unsafe extern "C" fn(*mut c_void,u64,u64,usize,u32,u32,usize,usize)->u32;
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct CommonInput{pub size:u32,pub version:u32,pub common:Option<CommonCallback>,pub tx:Option<Callback>,pub ledger:*mut c_void,pub generation:u64,pub nonce:u64}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct CommonPayload{pub common:Option<CommonCallback>,pub tx:Option<Callback>,pub ledger:*mut c_void,pub generation:u64,pub nonce:u64}
pub type Callback=unsafe extern "C" fn(*mut c_void,*const Event,*mut Reply)->u32;
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Source{pub size:u32,pub version:u32,pub callback:Option<Callback>,pub ledger:*mut c_void,pub generation:u64,pub nonce:u64,pub parent:usize}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Scope{pub size:u32,pub version:u32,pub callback:Option<Callback>,pub ledger:*mut c_void,pub generation:u64,pub nonce:u64,pub parent:usize,pub tree:u64,pub array:u64,pub occupant:u64,pub attempt:u64,pub index:u32,pub role:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Descriptor{pub logical:u64,pub serial:u64}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct TaggedDescriptor{pub logical:u64,pub serial:u64,pub semantics:u32,pub flags:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct ResultKey{pub native_return:i32,pub origin:u32,pub attempt:u64,pub failure:u64}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Shape{pub kind:u32,pub len:u32,pub inv:u32,pub map_dir:u32,pub flags:u64,pub codelet:u32,pub cpu_flags:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct RequestState{pub kind:u32,pub len:u32,pub inv:u32,pub map_dir:u32,pub flags:u64,pub eligible:[u64;2],pub max_children:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct CodeletAuthority{pub flags:u64,pub kind:i32,pub min_len:i32,pub max_len:i32,pub cpu_flags:i32,pub max_children:u32,pub family:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Role{pub state:u32,pub slots:u32,pub kind:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Transition{pub parent_state:u32,pub codelet:u32,pub child0:u32,pub child1:u32}
#[repr(C)]pub struct ModelTable{pub states:[RequestState;127],pub codelets:[CodeletAuthority;94],pub roles:[Role;11],pub transitions:[Transition;1099]}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Event{
 pub size:u32,pub version:u32,pub action:u32,pub kind:u32,pub generation:u64,pub nonce:u64,pub parent:usize,
 pub tree:u64,pub array:u64,pub occupant:u64,pub attempt:u64,pub parent_attempt:u64,pub serial:u64,pub predecessor:u64,pub created_occupant:u64,
 pub pointer:usize,pub logical:u64,pub physical:u64,pub child_array:u64,pub element_serial:u64,
 pub index:u32,pub role:u32,pub start_nb:u32,pub origin:u32,pub native_return:i32,pub flags:u32,pub failure:u64,pub shape:Shape
}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Reply{pub size:u32,pub version:u32,pub status:u32,pub flags:u32,pub serial:u64,pub occupant:u64,pub attempt:u64,pub parent_attempt:u64,pub tree:u64,pub result:ResultKey}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Footer{pub size:u32,pub version:u32,pub kind:u32,pub index:u32,pub source:Source,pub tree:u64,pub parent_array:u64,pub created_occupant:u64,pub creation_attempt:u64,pub serial:u64,pub logical:u64,pub physical:u64}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Ticket{pub tree:u64,pub serial:u64,pub parent_array:u64,pub created_occupant:u64,pub cleanup_occupant:u64,pub creation_attempt:u64,pub predecessor:u64,pub pointer:usize,pub logical:usize,pub physical:usize,pub index:u32,pub kind:u32,pub state:u32,pub flags:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Node{pub tree:u64,pub array:u64,pub occupant:u64,pub attempt:u64,pub index:u32,pub mode:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Attempt{pub id:u64,pub parent:u64,pub tree:u64,pub array:u64,pub occupant:u64,pub index:u32,pub kind:u32,pub start_nb:u32,pub state:u32,pub request_state:u32,pub codelet:u32,pub child0_state:u32,pub child_count:u32,pub result:ResultKey}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Root{pub tree:u64,pub element_serial:u64,pub array:u64,pub occupant:u64,pub last_attempt:u64,pub pointer:usize,pub element_pointer:usize,pub charged:usize,pub allocations:u32,pub pending:u32,pub role:u32,pub state:u32}
