/* GPL-3.0-only. Utility DLL: actual lock/lease around the accepted serial core. */
#define WIN32_LEAN_AND_MEAN
#define KPX_UTIL_BUILD
#include <windows.h>
#include "exec_bridge.h"
/* Exact accepted source, not a second implementation of its page protocol. */
#include "page.c"
#include "open.h"
typedef struct KPXOwner {
 SRWLOCK gate;PPRegistry page;KPRoCapV1 cap;KPXClaimV1 claim;KPXTicketV1 ticket;PPSnapshot scope;
 uint64_t owner_serial,next_scope,frames_created;
 uint32_t state,thread_id,leaf_used,local_fault,owner_thread,payload_initialized;
 uint64_t open_serial,open_next,open_frame,open_parent;KOStep open_callback;void *open_context;uint32_t open_stage,open_state,step_active,open_reserved;
} KPXOwner;
static SRWLOCK issuer_lock=SRWLOCK_INIT;
static uint64_t issuer_serial;
static int try_lock(KPXOwner *o){return TryAcquireSRWLockExclusive(&o->gate)!=0;}
static void unlock(KPXOwner *o){ReleaseSRWLockExclusive(&o->gate);}
static int open_allowed(KPXOwner *o){return !o->open_state||o->open_state==3||(o->open_state==2&&o->step_active);}
static int caller(KPXOwner *o){return o->thread_id==GetCurrentThreadId();}
static int known(KPXOwner *o){return o->state!=KPX_UNBOUND&&o->state!=KPX_CLOSED;}
static int claim_equal(const KPXClaimV1 *a,const KPXClaimV1 *b) {
 return a->size==sizeof(*a)&&b->size==sizeof(*b)&&a->version==1&&b->version==1&&
 a->owner_serial==b->owner_serial&&a->scope_serial==b->scope_serial&&a->thread_id==b->thread_id&&
 !a->reserved&&!b->reserved&&cap_equal(&a->cap,&b->cap);
}
static int ticket_equal(const KPXTicketV1 *a,const KPXTicketV1 *b) {
 return claim_equal(&a->claim,&b->claim)&&a->frame==b->frame&&a->borrow_serial==b->borrow_serial&&
 a->state==1&&b->state==1&&!a->reserved&&!b->reserved;
}
static int frame_equal(KPXOwner *o,const KPRoExecV1 *x) {
 return (uintptr_t)x==o->ticket.frame&&cap_equal(&x->cap,&o->scope.cap)&&
 x->local_ops==o->scope.remaining_ops&&x->local_bytes==o->scope.remaining_bytes&&
 x->ops_cap==o->scope.remaining_ops&&x->bytes_cap==o->scope.remaining_bytes&&
 x->block==o->scope.block&&x->state==1&&snap_equal(&o->page.current,&o->scope);
}
static int overlap(uintptr_t a,size_t an,uintptr_t b,size_t bn) {
 if(!a||!b||a>UINTPTR_MAX-an||b>UINTPTR_MAX-bn)return 1;
 return a<b+bn&&b<a+an;
}
static void report_init(KPXReportV1 *r){memset(r,0,sizeof(*r));r->size=sizeof(*r);r->version=1;}
uint32_t kpx_util_layout_v1(uint64_t *out,uint32_t n) {
 uint64_t values[]={1,16,sizeof(KPXOwner),__alignof(KPXOwner),sizeof(KPXClaimV1),sizeof(KPXTicketV1),
 sizeof(KPXReportV1),sizeof(KPXDiagV1),sizeof(KPRoExecV1),sizeof(PPSnapshot),sizeof(PPRequest),
 sizeof(SRWLOCK),sizeof(issuer_lock)+sizeof(issuer_serial),offsetof(KPXOwner,page),offsetof(KPXOwner,scope),offsetof(KPXTicketV1,frame)};
 if(!out||n!=16)return PP_POISONED;memcpy(out,values,sizeof(values));return PP_OK;
}
uint32_t kpx_util_init_v1(void *storage,uint64_t bytes,const PPSnapshot *s,PPBridge b) {
 KPXOwner *o=storage;uint64_t id;uint32_t code;
 if(!o||!s||bytes!=sizeof(*o)||(uintptr_t)o%__alignof(KPXOwner))return PP_POISONED;
 if(!try_lock(o))return PP_BUSY;
 if(o->state!=KPX_UNBOUND){unlock(o);return PP_POISONED;}
 if(!TryAcquireSRWLockExclusive(&issuer_lock)){unlock(o);return PP_BUSY;}
 if(issuer_serial==UINT64_MAX){ReleaseSRWLockExclusive(&issuer_lock);unlock(o);return PP_POISONED;}
 id=++issuer_serial;ReleaseSRWLockExclusive(&issuer_lock);
 code=pp_init(&o->page,s,b);
 if(!code){o->owner_serial=id;o->cap=s->cap;o->state=KPX_IDLE;o->owner_thread=GetCurrentThreadId();}
 unlock(o);return code;
}
static int ko_payload_retired(KPXOwner *o);
static uint32_t external_page(KPXOwner *o,const PPSnapshot *s,KPRoOutcomeV1 *out,uint32_t finish) {
 uint32_t code;
 if(!o||!s||!out)return PP_POISONED;
 if(!try_lock(o))return PP_BUSY;
 if(!known(o)){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 if(!finish&&o->local_fault){unlock(o);return PP_POISONED;}
 if(finish&&(o->open_state==1||o->open_state==2)){unlock(o);return PP_BUSY;}
 if(finish&&!ko_payload_retired(o)){unlock(o);return PP_POISONED;}
 if(!snap_equal(s,&o->page.current)){unlock(o);return PP_POISONED;}
 o->state=KPX_CALL;o->thread_id=GetCurrentThreadId();unlock(o);
 code=finish?pp_finish(&o->page,s,out):pp_bootstrap(&o->page,s,out);
 AcquireSRWLockExclusive(&o->gate);o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;
}
uint32_t kpx_util_bootstrap_v1(void *o,const PPSnapshot *s,KPRoOutcomeV1 *r){return external_page(o,s,r,0);}
uint32_t kpx_util_finish_v1(void *o,const PPSnapshot *s,KPRoOutcomeV1 *r){return external_page(o,s,r,1);}
uint32_t kpx_util_readback_v1(void *storage,const KPRoCapV1 *cap,PPSnapshot *s,PPStats *st) {
 KPXOwner *o=storage;uint32_t code;
 if(!o||!cap||!s||!st)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 code=pp_readback(&o->page,cap,s,st);unlock(o);return code;
}
uint32_t kpx_util_retire_v1(void *storage,const KPRoCapV1 *cap) {
 KPXOwner *o=storage;
 if(!o||!cap)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)||!cap_equal(cap,&o->cap)){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 if(o->open_state==1||o->open_state==2){unlock(o);return PP_BUSY;}
 if(o->local_fault||o->page.quarantined||o->open_reserved||o->page.current.pinned||o->page.current.borrow_active||
 o->page.current.page.root.request||o->page.busy){unlock(o);return PP_POISONED;}
 o->state=KPX_CLOSED;unlock(o);return PP_OK;
}
uint32_t kpx_util_claim_v1(void *storage,const PPSnapshot *s,KPXClaimV1 *out) {
 KPXOwner *o=storage;
 if(!o||!s||!out)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 if(o->local_fault||o->page.quarantined||o->page.current.pinned||!snap_equal(s,&o->page.current)||
 o->next_scope==UINT64_MAX){unlock(o);return PP_POISONED;}
 memset(&o->claim,0,sizeof(o->claim));o->claim.size=sizeof(o->claim);o->claim.version=1;
 o->claim.owner_serial=o->owner_serial;o->claim.scope_serial=++o->next_scope;
 o->claim.thread_id=GetCurrentThreadId();o->claim.cap=s->cap;o->scope=*s;
 o->thread_id=o->claim.thread_id;o->state=KPX_CLAIMED;o->leaf_used=0;
 memset(&o->ticket,0,sizeof(o->ticket));*out=o->claim;unlock(o);return PP_OK;
}
uint32_t kpx_util_cancel_claim_v1(void *storage,const KPXClaimV1 *claim) {
 KPXOwner *o=storage;
 if(!o||!claim)return PP_POISONED;/* Original-holder cleanup retains its live receipt/frame while waiting. */
 AcquireSRWLockExclusive(&o->gate);
 if(!claim_equal(claim,&o->claim)||claim->thread_id!=GetCurrentThreadId()){unlock(o);return PP_POISONED;}
 if(o->state==KPX_IDLE&&!o->ticket.state){unlock(o);return PP_OK;}
 if(o->state!=KPX_CLAIMED){unlock(o);return PP_POISONED;}
 o->state=KPX_IDLE;o->thread_id=0;unlock(o);return PP_OK;
}
uint32_t kpx_util_attach_v1(void *storage,const KPXClaimV1 *claim,KPRoExecV1 *x,KPXTicketV1 *out) {
 KPXOwner *o=storage;uint32_t code;
 if(!o||!claim||!x||!out)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(o->state!=KPX_CLAIMED){code=o->state==KPX_CLOSED?PP_POISONED:PP_BUSY;unlock(o);return code;}
 if(!caller(o)||!claim_equal(claim,&o->claim)||(uintptr_t)x%__alignof(KPRoExecV1)||
 overlap((uintptr_t)x,sizeof(*x),(uintptr_t)o,sizeof(*o))||
 overlap((uintptr_t)x,sizeof(*x),(uintptr_t)claim,sizeof(*claim))||
 overlap((uintptr_t)x,sizeof(*x),(uintptr_t)out,sizeof(*out))||o->frames_created==UINT64_MAX){unlock(o);return PP_POISONED;}
 o->state=KPX_ATTACHING;o->frames_created++;
 o->ticket.claim=o->claim;o->ticket.frame=(uintptr_t)x;unlock(o);
 code=enter(&o->page,&o->scope,x,0);
 AcquireSRWLockExclusive(&o->gate);
 if(code){o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;}
 o->scope=o->page.current;o->ticket.borrow_serial=o->scope.borrow_serial;o->ticket.state=1;
 o->state=KPX_ACTIVE;*out=o->ticket;unlock(o);return PP_OK;
}
uint32_t kpx_util_lookup_v1(void *storage,const KPXTicketV1 *ticket,KPRoExecV1 *x,uintptr_t query,KPXReportV1 *out) {
 KPXOwner *o=storage;uint32_t found;
 if(!o||!ticket||!x||!out)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(o->state!=KPX_ACTIVE){found=known(o)?PP_BUSY:PP_POISONED;unlock(o);return found;}
 if(!caller(o)){unlock(o);return PP_BUSY;}
 if(!ticket_equal(ticket,&o->ticket)||(uintptr_t)x!=o->ticket.frame||o->leaf_used||
 overlap((uintptr_t)out,sizeof(*out),(uintptr_t)o,sizeof(*o))||overlap((uintptr_t)out,sizeof(*out),(uintptr_t)x,sizeof(*x))){unlock(o);return PP_POISONED;}
 if(o->local_fault){unlock(o);return PP_POISONED;}
 if(!frame_equal(o,x)){o->local_fault=PP_POISONED;unlock(o);return PP_POISONED;}
 o->state=KPX_LEAF;unlock(o);
 found=query&&query==o->page.original.page.root.pointer&&query==o->page.current.page.root.pointer&&
 !o->page.physical_dead&&(o->page.current.phase==PP_LIVE||o->page.current.phase==PP_ALLOCATED);
 memset(&x->scratch.outcome,0,sizeof(x->scratch.outcome));x->scratch.outcome.size=sizeof(x->scratch.outcome);x->scratch.outcome.version=1;
 report_init(out);out->owner_serial=ticket->claim.owner_serial;out->scope_serial=ticket->claim.scope_serial;
 out->utility_frame=(uintptr_t)x;out->borrow_serial=ticket->borrow_serial;
 out->remaining_ops=x->local_ops;out->remaining_bytes=x->local_bytes;out->found=found;out->leaf_calls=1;out->ticket_valid=1;
 AcquireSRWLockExclusive(&o->gate);o->leaf_used=1;o->state=KPX_ACTIVE;unlock(o);return PP_OK;
}
uint32_t kpx_util_end_v1(void *storage,const KPXTicketV1 *ticket,KPRoExecV1 *x) {
 KPXOwner *o=storage;uint32_t code,fault;
 if(!o||!ticket||!x)return PP_POISONED;/* Original-holder cleanup retains its live receipt/frame while waiting. */
 AcquireSRWLockExclusive(&o->gate);
 if(o->state!=KPX_ACTIVE){code=known(o)?PP_BUSY:PP_POISONED;unlock(o);return code;}
 if(!caller(o)){unlock(o);return PP_BUSY;}
 if(!ticket_equal(ticket,&o->ticket)||(uintptr_t)x!=o->ticket.frame){unlock(o);return PP_POISONED;}
 if(!frame_equal(o,x))o->local_fault=PP_POISONED;
 o->state=KPX_ENDING;fault=o->local_fault;unlock(o);
 /* Return original work from saved native authority, never a changed frame. */
 code=leave(&o->page);
 AcquireSRWLockExclusive(&o->gate);o->state=KPX_IDLE;o->thread_id=0;unlock(o);
 return code?code:fault;
}
uint32_t kpx_util_diag_v1(void *storage,const KPRoCapV1 *cap,KPXDiagV1 *out) {
 KPXOwner *o=storage;
 if(!o||!cap||!out)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)||!cap_equal(cap,&o->cap)){unlock(o);return PP_POISONED;}
 memset(out,0,sizeof(*out));out->size=sizeof(*out);out->version=1;out->state=o->state;out->thread_id=o->thread_id;
 out->owner_serial=o->owner_serial;out->scope_serial=o->next_scope;out->frame=o->ticket.frame;
 out->frames_created=o->frames_created;out->borrow_serial=o->ticket.borrow_serial;out->leaf_used=o->leaf_used;out->local_fault=o->local_fault;
 unlock(o);return PP_OK;
}
uint32_t kpx_util_callback_stats_v1(void *storage,const KPRoCapV1 *cap,PPStats *out) {
 KPXOwner *o=storage;
 if(!o||!cap||!out)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)||!caller(o)||!cap_equal(cap,&o->cap)||
 (o->state!=KPX_CALL&&o->state!=KPX_ATTACHING&&o->state!=KPX_ENDING&&o->state!=KPX_ADVANCING)){unlock(o);return PP_BUSY;}
 memset(out,0,sizeof(*out));out->original_pointer=o->page.original.page.root.pointer;out->free_count=o->page.free_count;
 out->cleanup_remaining=o->page.cleanup_remaining;out->last_frame=o->page.last_frame;
 out->busy=o->page.busy;out->physical_dead=o->page.physical_dead;out->quarantined=o->page.quarantined;out->used=o->page.used;
 unlock(o);return PP_OK;
}

/* GPL-3.0-only. Called only without an original claim or borrowed Exec. */
uint32_t kpx_util_advance_v1(void *storage,const PPSnapshot *from,uint32_t next,PPSnapshot *out) {
 KPXOwner *o=storage;PPRequest q;PPSnapshot expected,reply;uint32_t code;
 static const uint64_t ops[8]={160,272,272,592,256,128,448,192};
 static const uint64_t bytes[8]={81920,139264,139264,25344,131072,65536,70656,98304};
 if(!o||!from||!out||overlap((uintptr_t)out,sizeof(*out),(uintptr_t)o,sizeof(*o))||
    overlap((uintptr_t)out,sizeof(*out),(uintptr_t)from,sizeof(*from)))return PP_POISONED;
 if(!try_lock(o))return PP_BUSY;
 if(!known(o)){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 if(o->owner_thread!=GetCurrentThreadId()){unlock(o);return PP_POISONED;}
 if(o->local_fault||o->page.quarantined||o->page.busy||o->page.current.pinned||
    o->page.current.borrow_active||!snap_equal(from,&o->page.current)||
    from->phase!=PP_LIVE||from->block<1||from->block>=8||next!=from->block+1||
    from->revision==UINT64_MAX){unlock(o);return PP_POISONED;}
 expected=*from;expected.block=next;expected.remaining_ops=ops[next-1];
 expected.remaining_bytes=bytes[next-1];expected.revision++;
 memset(&q,0,sizeof(q));q.size=sizeof(q);q.version=1;q.action=PP_ADVANCE;
 q.flags=next;q.block=from->block;q.revision=from->revision;
 q.borrow_serial=from->borrow_serial;q.expected_page=from->page;
 memset(&reply,0,sizeof(reply));
 o->state=KPX_ADVANCING;o->thread_id=GetCurrentThreadId();unlock(o);
 code=o->page.bridge.snapshot(o->page.bridge.context,&from->cap,&q,&reply);
 AcquireSRWLockExclusive(&o->gate);
 /* Never refund, reset or adopt an uncertain callback prefix. */
 if(code||!snap_equal(&expected,&reply)) {
  o->page.quarantined=1;o->local_fault=PP_POISONED;
  if(!code)code=PP_POISONED;
 } else {o->page.current=reply;*out=reply;}
 o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;
}

#include "owned_guard.c"
#include "owned.c"
static int ko_payload_retired(KPXOwner *o){return !o->payload_initialized||o->page.physical_dead||ko_empty(ko_state(o));}

/* Owned admission is authenticated through the original snapshot bridge. */

#include "open_util.c"

/* GPL-3.0-only. One exact original-bridge debit before actual fixed lookup. */
__declspec(dllexport) uint32_t kpx_util_guard_cost_v1(void *raw,const PPSnapshot *s,PPSnapshot *out){
 KPXOwner *o=raw;PPSnapshot expected,reply;PPRequest q;uint64_t ops,bytes;uint32_t code;
 if(!o||!s||!out)return PP_POISONED;
 if(overlap((uintptr_t)out,sizeof(*out),(uintptr_t)o,sizeof(*o))||overlap((uintptr_t)out,sizeof(*out),(uintptr_t)s,sizeof(*s)))return PP_POISONED;
 if(!try_lock(o))return PP_BUSY;
 if(!known(o)||o->owner_thread!=GetCurrentThreadId()||o->state!=KPX_IDLE||!open_allowed(o)||o->local_fault||o->page.quarantined||s->phase!=PP_LIVE||s->borrow_active||!snap_equal(s,&o->page.current)||(s->block!=4&&s->block!=7)||s->revision==UINT64_MAX){unlock(o);return PP_POISONED;}
 if(overlap((uintptr_t)out,sizeof(*out),o->page.original.page.root.pointer,4096)){unlock(o);return PP_POISONED;}
 if(o->open_state==2&&overlap((uintptr_t)out,sizeof(*out),o->open_frame,160)){unlock(o);return PP_POISONED;}
 if(o->payload_initialized){uint32_t i;KOState *p=ko_state(o);for(i=0;i<12;i++)if(p->roots[i].pointer&&p->roots[i].request&&overlap((uintptr_t)out,sizeof(*out),p->roots[i].pointer,p->roots[i].request)){unlock(o);return PP_POISONED;}}
 ops=s->block==4?296:96;bytes=s->block==4?5504:2304;expected=*s;
 if(!debit(&expected,ops,bytes)){unlock(o);return PP_LIMIT;}expected.revision++;
 memset(&q,0,sizeof(q));memset(&reply,0,sizeof(reply));q.size=160;q.version=1;q.action=7;q.revision=s->revision;q.borrow_serial=s->borrow_serial;q.block=s->block;q.expected_page=s->page;q.debit_ops=ops;q.debit_bytes=bytes;
 o->state=KPX_ADVANCING;o->thread_id=GetCurrentThreadId();unlock(o);
 code=o->page.bridge.snapshot(o->page.bridge.context,&s->cap,&q,&reply);
 AcquireSRWLockExclusive(&o->gate);
 if(code||!snap_equal(&expected,&reply)){o->page.quarantined=1;o->local_fault=PP_POISONED;if(!code)code=PP_POISONED;}
 else{o->page.current=reply;*out=reply;}
 o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;
}

#include "cap_scope.c"

#include "format_api.c"
