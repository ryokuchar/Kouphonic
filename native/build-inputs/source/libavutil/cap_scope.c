/* GPL-3.0-only. Included in avutil after the owned leaf. No Ledger cast. */
typedef struct KPCapScope {
 KPXOwner *owner;PPSnapshot snapshot;KOBridge bridge;uint64_t owner_serial;
 uint32_t thread,operation,used,reserved;
} KPCapScope;
/* One borrowed automatic frame per calling thread. Never an owner registry.
 * Only the synchronous original invocation may install/remove this pointer. */
static __declspec(thread) KPCapScope *kc_scope;
_Static_assert(sizeof(KPCapScope)==384,"explicit synchronous scope");
static uint32_t kc_take(const KPRoCapV1 *cap,uint32_t op,KPCapScope **out){
 KPCapScope *s=kc_scope;
 if(!s||!cap||s->used||s->operation!=op||s->thread!=GetCurrentThreadId()||
    s->owner_serial!=s->owner->owner_serial||!cap_equal(cap,&s->snapshot.cap))return PP_POISONED;
 /* Consume before foreign code. Reentrant calls cannot use this scope. */
 s->used=1;*out=s;return PP_OK;
}
static int kc_alias(KPCapScope *s,const KPRoCapV1 *cap,const void *p,size_t n){
 KPXOwner *o=s->owner;uintptr_t a=(uintptr_t)p;uint32_t i;
 if(!p||overlap(a,n,(uintptr_t)s,sizeof(*s))||overlap(a,n,(uintptr_t)cap,sizeof(*cap))||
    overlap(a,n,(uintptr_t)o,sizeof(*o)))return 1;
 if(o->page.original.page.root.pointer&&overlap(a,n,o->page.original.page.root.pointer,4096))return 1;
 if(o->open_state==2&&overlap(a,n,o->open_frame,160))return 1;
 if(o->payload_initialized&&!o->page.physical_dead){KOState *v=ko_state(o);for(i=0;i<12;i++)
  if(v->roots[i].pointer&&v->roots[i].request&&overlap(a,n,v->roots[i].pointer,v->roots[i].request))return 1;}
 return 0;
}
__declspec(dllexport) uint32_t kp_reqopt_set_literal_v1(const KPRoCapV1 *cap,uint32_t key,uint32_t value,uint32_t flags,KPRoRefV1 *out,KPRoOutcomeV1 *result){
 KPCapScope *s;KPRoRefV1 none={0};uint32_t code=kc_take(cap,1,&s);if(code)return code;
 if(key!=1||value!=1||flags||kc_alias(s,cap,out,sizeof(*out))||kc_alias(s,cap,result,sizeof(*result)))return PP_POISONED;
 return kpx_util_owned_v1(s->owner,&s->snapshot,s->bridge,1,0,0,none,out,result);
}
__declspec(dllexport) uint32_t kp_reqopt_copy_v1(const KPRoCapV1 *cap,KPRoRefV1 input,uint32_t destination,uint32_t flags,KPRoRefV1 *out,KPRoOutcomeV1 *result){
 KPCapScope *s;uint32_t code=kc_take(cap,2,&s);if(code)return code;
 if(kc_alias(s,cap,out,sizeof(*out))||kc_alias(s,cap,result,sizeof(*result)))return PP_POISONED;
 return kpx_util_owned_v1(s->owner,&s->snapshot,s->bridge,2,destination,flags,input,out,result);
}
__declspec(dllexport) uint32_t kp_reqopt_free_v1(const KPRoCapV1 *cap,KPRoRefV1 *inout,KPRoOutcomeV1 *result){
 KPCapScope *s;KPRoRefV1 input;uint32_t code=kc_take(cap,3,&s);if(code)return code;
 if(kc_alias(s,cap,inout,sizeof(*inout))||kc_alias(s,cap,result,sizeof(*result)))return PP_POISONED;
 input=*inout;return kpx_util_owned_v1(s->owner,&s->snapshot,s->bridge,3,input.slot,0,input,inout,result);
}
__declspec(dllexport) uint32_t kpx_util_cap_layout_v1(uint64_t *out,uint32_t n){
 const uint64_t v[8]={1,8,sizeof(KPCapScope),__alignof(KPCapScope),sizeof(kc_scope),3,1,0};
 if(!out||n!=8)return PP_POISONED;memcpy(out,v,sizeof(v));return PP_OK;
}
/* Private synchronous entry, not another Cap-only ABI. The source supplies its
 * real native storage and full current record, never Cap.ledger as an owner. */
__declspec(dllexport) uint32_t kpx_util_cap_invoke_v1(void *storage,const PPSnapshot *snapshot,KOBridge bridge,uint32_t op,uint32_t destination,uint32_t flags,KPRoRefV1 input,KPRoRefV1 *out,KPRoOutcomeV1 *result){
 KPXOwner *o=storage;KPCapScope scope;uint32_t code;
 if(!o||!snapshot||!out||!result||!bridge.callback||bridge.context!=snapshot->cap.ledger||op<1||op>3||
    destination>=3||kc_scope||ko_output_alias(o,snapshot,out,result,0))return PP_POISONED;
 if((op==1&&(destination||flags||input.dictionary_serial||input.slot||input.role))||
    (op==3&&(flags||destination!=input.slot)))return PP_POISONED;
 if(!try_lock(o))return PP_BUSY;
 if(!known(o)||o->owner_thread!=GetCurrentThreadId()||!snap_equal(snapshot,&o->page.current)||
    !cap_equal(&snapshot->cap,&o->cap)){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 if(o->local_fault||o->page.quarantined||o->page.physical_dead||snapshot->phase!=PP_LIVE||
    ko_output_alias(o,snapshot,out,result,1)){unlock(o);return PP_POISONED;}
 memset(&scope,0,sizeof(scope));scope.owner=o;scope.snapshot=*snapshot;scope.bridge=bridge;
 scope.owner_serial=o->owner_serial;scope.thread=GetCurrentThreadId();scope.operation=op;unlock(o);
 kc_scope=&scope;
 if(op==1)code=kp_reqopt_set_literal_v1(&scope.snapshot.cap,1,1,flags,out,result);
 else if(op==2)code=kp_reqopt_copy_v1(&scope.snapshot.cap,input,destination,flags,out,result);
 else{KPRoRefV1 local=input;code=kp_reqopt_free_v1(&scope.snapshot.cap,&local,result);if(!code)*out=local;}
 /* No host callback unwinds over C: all Rust callbacks catch their own unwind.
  * Uncertain replies return normally with original quarantine/debt retained. */
 kc_scope=NULL;return code;
}

/* Exact remaining utility-owned signatures. Format-facing APIs are separate. */
__declspec(dllexport) uint32_t kp_reqopt_bootstrap_v1(const KPRoCapV1 *cap,KPRoOutcomeV1 *result){
 KPCapScope *s;uint32_t code=kc_take(cap,5,&s);if(code)return code;
 if(kc_alias(s,cap,result,sizeof(*result)))return PP_POISONED;
 return kpx_util_bootstrap_v1(s->owner,&s->snapshot,result);
}
__declspec(dllexport) uint32_t kp_reqopt_finish_v1(const KPRoCapV1 *cap,KPRoOutcomeV1 *result){
 KPCapScope *s;uint32_t code=kc_take(cap,6,&s);if(code)return code;
 if(kc_alias(s,cap,result,sizeof(*result)))return PP_POISONED;
 return kpx_util_finish_v1(s->owner,&s->snapshot,result);
}
__declspec(dllexport) uint32_t kp_reqopt_move_residual_v1(const KPRoCapV1 *cap,KPRoRefV1 *source,KPRoRefV1 *destination,KPRoOutcomeV1 *result){
 KPCapScope *s;KPRoRefV1 out={0};uint32_t code=kc_take(cap,4,&s);if(code)return code;
 if(kc_alias(s,cap,source,sizeof(*source))||kc_alias(s,cap,destination,sizeof(*destination))||kc_alias(s,cap,result,sizeof(*result))||
    overlap((uintptr_t)source,16,(uintptr_t)destination,16)||overlap((uintptr_t)source,16,(uintptr_t)result,48)||
    overlap((uintptr_t)destination,16,(uintptr_t)result,48)||destination->dictionary_serial||destination->slot||destination->role||
    !source->dictionary_serial||source->slot!=2||source->role!=2)return PP_POISONED;
 code=kpx_util_owned_v1(s->owner,&s->snapshot,s->bridge,4,2,0,*source,&out,result);
 if(!code){*destination=out;memset(source,0,sizeof(*source));}return code;
}
__declspec(dllexport) uint32_t kpx_util_owned_api_layout_v1(uint64_t *out,uint32_t n){
 const uint64_t v[8]={1,8,sizeof(KPCapScope),__alignof(KPCapScope),sizeof(kc_scope),6,sizeof(kg_cells)+sizeof(kg_gate),3};
 if(!out||n!=8)return PP_POISONED;memcpy(out,v,sizeof(v));return PP_OK;
}
/* Separate op4..6 entry preserves every old op1..3 admission/refusal contract. */
__declspec(dllexport) uint32_t kpx_util_owned_api_invoke_v1(void *storage,const PPSnapshot *snapshot,KOBridge bridge,uint32_t op,uint32_t destination,uint32_t flags,KPRoRefV1 input,KPRoRefV1 *out,KPRoOutcomeV1 *result){
 KPXOwner *o=storage;KPCapScope scope;uint32_t code;uintptr_t a=(uintptr_t)out,b=(uintptr_t)result;
 if(!o||!snapshot||!out||!result||!bridge.callback||bridge.context!=snapshot->cap.ledger||op<4||op>6||kc_scope||flags||
    (op==4?(destination!=2):(destination||input.dictionary_serial||input.slot||input.role))||
    overlap(a,16,b,48)||overlap(a,16,(uintptr_t)o,sizeof(*o))||overlap(b,48,(uintptr_t)o,sizeof(*o))||
    overlap(a,16,(uintptr_t)snapshot,sizeof(*snapshot))||overlap(b,48,(uintptr_t)snapshot,sizeof(*snapshot)))return PP_POISONED;
 if(!try_lock(o))return PP_BUSY;
 if(!known(o)||o->owner_thread!=GetCurrentThreadId()||!snap_equal(snapshot,&o->page.current)||!cap_equal(&snapshot->cap,&o->cap)){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 if((op==5&&(o->local_fault||o->page.quarantined||snapshot->phase!=PP_NONE||snapshot->block!=1))||
    (op==4&&(o->local_fault||o->page.quarantined||o->page.physical_dead||snapshot->phase!=PP_LIVE))||
    (op==6&&snapshot->phase!=PP_LIVE&&snapshot->phase!=PP_ALLOCATED)){unlock(o);return PP_POISONED;}
 memset(&scope,0,sizeof(scope));scope.owner=o;scope.snapshot=*snapshot;scope.bridge=bridge;scope.owner_serial=o->owner_serial;
 scope.thread=GetCurrentThreadId();scope.operation=op;
 if(kc_alias(&scope,&scope.snapshot.cap,out,16)||kc_alias(&scope,&scope.snapshot.cap,result,48)){unlock(o);return PP_POISONED;}unlock(o);
 kc_scope=&scope;
 if(op==5)code=kp_reqopt_bootstrap_v1(&scope.snapshot.cap,result);
 else if(op==6)code=kp_reqopt_finish_v1(&scope.snapshot.cap,result);
 else{KPRoRefV1 local=input,target={0};code=kp_reqopt_move_residual_v1(&scope.snapshot.cap,&local,&target,result);if(!code)*out=target;}
 kc_scope=NULL;return code;
}
