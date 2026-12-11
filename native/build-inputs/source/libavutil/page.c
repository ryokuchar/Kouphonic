/* GPL-3.0-only. C page protocol linked only into the standalone test target. */
#include "page.h"
#include <string.h>
#include <libavutil/mem.h>
#if defined(_MSC_VER)
#define NOINLINE __declspec(noinline)
#else
#define NOINLINE __attribute__((noinline))
#endif
static int cap_equal(const KPRoCapV1 *a,const KPRoCapV1 *b) {
 return a->size==b->size&&a->version==b->version&&a->ledger==b->ledger&&a->event==b->event&&
 a->source_generation==b->source_generation&&a->source_lease==b->source_lease&&
 a->owner_nonce==b->owner_nonce&&a->work_epoch==b->work_epoch&&
 a->constructor_serial==b->constructor_serial&&a->domain==b->domain&&
 a->work_kind==b->work_kind&&a->key_tag==b->key_tag&&a->value_tag==b->value_tag&&
 a->flags==b->flags&&a->reserved==b->reserved;
}
static int valid_cap(const KPRoCapV1 *c) {
 return c&&c->size==sizeof(*c)&&c->version==1&&c->ledger&&c->event&&
 c->source_generation&&c->source_lease&&c->owner_nonce&&c->work_epoch&&c->constructor_serial&&
 c->domain==KP_RO_DOMAIN&&c->work_kind==1&&c->key_tag==1&&c->value_tag==1&&!c->flags&&!c->reserved;
}
static int page_equal(const KPRoPageAnchorV1 *a,const KPRoPageAnchorV1 *b) {
 /* These own records have no padding; every field is initialized at the boundary. */
 return memcmp(a,b,sizeof(*a))==0;
}
static int snap_equal(const PPSnapshot *a,const PPSnapshot *b) {
 return cap_equal(&a->cap,&b->cap)&&memcmp(a,b,16)==0&&
 page_equal(&a->page,&b->page)&&memcmp(&a->work,&b->work,sizeof(a->work))==0&&
 a->revision==b->revision&&a->borrow_serial==b->borrow_serial&&
 a->remaining_ops==b->remaining_ops&&a->remaining_bytes==b->remaining_bytes&&
 a->borrow_active==b->borrow_active&&a->pinned==b->pinned&&
 a->retirement_fault==b->retirement_fault&&a->reserved==b->reserved;
}
static void outcome(KPRoOutcomeV1 *o,uint32_t status,int code,uint32_t retirement) {
 memset(o,0,sizeof(*o));o->size=sizeof(*o);o->version=1;o->status=status;
 o->native_code=code;o->primary_kind=code?KP_RO_CAUSE_NATIVE:status==PP_LIMIT?KP_RO_CAUSE_QUOTA:status?KP_RO_CAUSE_AUTHORITY:KP_RO_CAUSE_NONE;
 o->retirement_status=retirement;
}
static void quarantine(PPRegistry *r) {r->quarantined=1;}
/* Derive complete replies from the saved original, never from a changed
 * returned ledger. Semantic debits are exact, not merely monotone/conserved. */
static int debit(PPSnapshot *s,uint64_t ops,uint64_t bytes) {
 if(s->remaining_ops<ops||s->remaining_bytes<bytes||
    s->work.actual_ops>s->work.prepaid_ops||s->work.actual_bytes>s->work.prepaid_bytes||
    ops>s->work.prepaid_ops-s->work.actual_ops||bytes>s->work.prepaid_bytes-s->work.actual_bytes)return 0;
 s->remaining_ops-=ops;s->remaining_bytes-=bytes;
 s->work.actual_ops+=ops;s->work.actual_bytes+=bytes;return 1;
}
static int expected_handoff(PPSnapshot *s,const PPRequest *q) {
 if(s->revision==UINT64_MAX)return 0;
 if(q->action==PP_BORROW) {
  if(s->borrow_active||s->borrow_serial==UINT64_MAX)return 0;
  if(!debit(s,q->debit_ops,q->debit_bytes))return 0;
  if(q->flags==PP_CLEANUP) {
   if(s->work.cleanup_steps<8)return 0;
   s->work.cleanup_steps-=8;
  }
  s->borrow_serial++;s->borrow_active=1;
 } else if(q->action==PP_END) {
  if(!s->borrow_active)return 0;
  s->borrow_active=0;
 } else return 0;
 s->revision++;return 1;
}
static int expected_event(PPSnapshot *s,uint32_t action,uint32_t code,uintptr_t pointer) {
 int material=action==KP_RO_PAGE_RESERVE||action==KP_RO_PAGE_OBSERVE||action==KP_RO_PAGE_COMMIT;
 int admitted=1;uint32_t origin;
 if(s->revision==UINT64_MAX||s->borrow_active!=1)return 0;
 if(code!=PP_OK&&code!=PP_LIMIT&&code!=PP_CALLBACK)return 0;
 if(material) {
  admitted=debit(s,8,8192);
  if(!admitted&&code==PP_OK)return 0;
 } else if(code==PP_LIMIT)return 0;
 switch(action) {
 case KP_RO_PAGE_RESERVE:
  if(s->phase!=PP_NONE||pointer)return 0;
  if(code==PP_OK) {
   if(s->page.root.allocation_serial==UINT64_MAX||s->page.page_serial==UINT64_MAX)return 0;
   s->page.root.allocation_serial++;s->page.page_serial++;
   s->page.root.request=4096;s->page.root.constructor_serial=s->cap.constructor_serial;
   s->page.root.state=PP_EMPTY;s->page.root.kind=KP_RO_KIND_PAGE;
   s->page.state=PP_EMPTY;s->page.registry_attached=1;s->phase=PP_EMPTY;
  }
  break;
 case KP_RO_PAGE_OBSERVE:
  if(s->phase!=PP_EMPTY||!pointer||s->page.root.pointer)return 0;
  s->page.root.pointer=pointer;s->page.root.state=PP_ALLOCATED;
  s->page.state=PP_ALLOCATED;s->phase=PP_ALLOCATED;
  break;
 case KP_RO_PAGE_COMMIT:
  if(s->phase!=PP_ALLOCATED||!pointer||pointer!=s->page.root.pointer)return 0;
  if(code==PP_OK) {s->page.root.state=PP_LIVE;s->page.state=PP_LIVE;s->phase=PP_LIVE;}
  break;
 case KP_RO_PAGE_ROLLBACK_NULL:
  if(s->phase!=PP_EMPTY||pointer||s->page.root.pointer||s->work.cleanup_steps<8)return 0;
  s->work.cleanup_steps-=8;
  if(code==PP_OK) {
   s->page.root.state=KP_RO_NO_ROOT;s->page.root.request=0;
   s->page.state=PP_RETIRED;s->page.registry_attached=0;s->phase=PP_RETIRED;
  } else {s->page.root.state=KP_RO_PENDING_DEBT;s->page.state=PP_PENDING_DEBT;s->phase=PP_PENDING_DEBT;}
  break;
 case KP_RO_PAGE_FREE_ACK:
  if((s->phase!=PP_ALLOCATED&&s->phase!=PP_LIVE)||!pointer||pointer!=s->page.root.pointer)return 0;
  origin=s->phase==PP_ALLOCATED?KP_RO_ORIGINAL_PENDING:KP_RO_ORIGINAL_COMMITTED;
  s->page.root.physical_dead=1;
  if(code==PP_OK) {
   s->page.root.state=KP_RO_NO_ROOT;s->page.root.pointer=0;s->page.root.request=0;
   s->page.state=PP_RETIRED;s->page.registry_attached=0;s->phase=PP_RETIRED;
  } else {s->page.root.state=PP_DEAD|origin;s->page.state=PP_DEAD;s->phase=PP_DEAD;}
  break;
 default:return 0;
 }
 if(code==PP_CALLBACK) {
  s->pinned=1;if(!s->retirement_fault)s->retirement_fault=PP_CALLBACK;
 }
 s->revision++;return 1;
}
static uint32_t handoff(PPRegistry *r,uint32_t action,uint32_t cleanup) {
 PPRequest q;PPSnapshot s,expected=r->current;uint32_t code;
 memset(&q,0,sizeof(q));memset(&s,0,sizeof(s));q.size=sizeof(q);q.version=1;
 q.action=action;q.flags=cleanup?PP_CLEANUP:0;q.revision=expected.revision;
 q.borrow_serial=expected.borrow_serial;q.expected_page=expected.page;q.block=expected.block;
 if(action==PP_BORROW&&!cleanup){q.debit_ops=8;q.debit_bytes=16384;}
 s.size=sizeof(s);s.version=1;
 code=r->bridge.snapshot(r->bridge.context,&expected.cap,&q,&s);
 /* Failed replies may follow persistent mutation; retain original authority. */
 if(code){if(code!=PP_LIMIT)quarantine(r);return code;}
 if(!expected_handoff(&expected,&q)||!snap_equal(&s,&expected)) {quarantine(r);return PP_POISONED;}
 r->current=s;return PP_OK;
}
static uint32_t enter(PPRegistry *r,const PPSnapshot *authority,KPRoExecV1 *x,uint32_t cleanup) {
 uint32_t code;
 if(r->busy)return PP_BUSY;
 if(!r->attached||r->quarantined||!snap_equal(authority,&r->current))return PP_POISONED;
 r->busy=1;code=handoff(r,PP_BORROW,cleanup);
 if(code){r->busy=0;return code;}
 /* Initialize only used external fields; no page-local scratch. */
 x->cap=r->current.cap;x->local_ops=r->current.remaining_ops;x->local_bytes=r->current.remaining_bytes;
 x->ops_cap=x->local_ops;x->bytes_cap=x->local_bytes;x->block=r->current.block;x->state=1;
 r->last_frame=(uintptr_t)x;return PP_OK;
}
static uint32_t leave(PPRegistry *r) {
 uint32_t code=handoff(r,PP_END,1);if(code)quarantine(r);r->busy=0;return code;
}
static uint32_t event(PPRegistry *r,KPRoExecV1 *x,uint32_t action,uint32_t flags,uintptr_t pointer) {
 KPRoEventV1 *e=&x->scratch.event;KPRoOutcomeV1 *o=&x->scratch.outcome;
 PPRequest q;PPSnapshot s,expected=r->current;uint32_t code,read_code;
 memset(e,0,sizeof(*e));memset(o,0,sizeof(*o));e->size=sizeof(*e);e->version=1;
 e->action=action;e->row=12;e->kind=KP_RO_KIND_PAGE;e->flags=flags;
 e->allocation_serial=expected.page.root.allocation_serial;e->pointer=pointer;
 if(expected.revision==UINT64_MAX){quarantine(r);return PP_POISONED;}
 e->request=4096;e->sequence=expected.revision+1;o->size=sizeof(*o);o->version=1;
 x->page_journal=r->original;
 code=x->cap.event(x->cap.ledger,&x->cap,e,o);
 /* Prefix facts may persist after refusal/panic; validate their exact transition. */
 memset(&q,0,sizeof(q));memset(&s,0,sizeof(s));q.size=sizeof(q);q.version=1;
 q.action=PP_READBACK;q.revision=e->sequence;q.borrow_serial=expected.borrow_serial;
 q.block=expected.block;q.expected_page=expected.page;s.size=sizeof(s);s.version=1;
 read_code=r->bridge.snapshot(r->bridge.context,&x->cap,&q,&s);
 if(read_code||!expected_event(&expected,action,code,pointer)||!snap_equal(&s,&expected)) {
  quarantine(r);return PP_POISONED;
 }
 r->current=s;x->local_ops=s.remaining_ops;x->local_bytes=s.remaining_bytes;
 return code;
}
uint32_t pp_init(PPRegistry *r,const PPSnapshot *s,PPBridge bridge) {
 KPRoPageAnchorV1 empty;memset(&empty,0,sizeof(empty));
 if(!r||!s||r->attached||!valid_cap(&s->cap)||s->size!=sizeof(*s)||s->version!=1||
 s->phase!=PP_NONE||s->borrow_active||s->pinned||s->reserved||!page_equal(&s->page,&empty)||
 s->revision>UINT64_MAX-256||s->borrow_serial>UINT64_MAX-8||
 !s->block||s->block>8||s->work.epoch!=s->cap.work_epoch||s->remaining_ops>s->work.prepaid_ops||
 s->remaining_bytes>s->work.prepaid_bytes||s->work.actual_ops>s->work.prepaid_ops||
 s->work.actual_bytes>s->work.prepaid_bytes||s->work.prepaid_ops>4096||s->work.prepaid_bytes>1048576||
 bridge.context!=s->cap.ledger||!bridge.snapshot)return PP_POISONED;
 memset(r,0,sizeof(*r));r->current=*s;r->bridge=bridge;r->attached=1;r->cleanup_remaining=134;
 r->original.cap=s->cap;return PP_OK;
}
NOINLINE uint32_t pp_bootstrap(PPRegistry *r,const PPSnapshot *a,KPRoOutcomeV1 *out) {
 KPRoExecV1 x;uint32_t code,end;void *p;
 if(!r||!a||!out)return PP_POISONED;
 if(r->busy){outcome(out,PP_BUSY,0,0);return PP_BUSY;}
 if(r->used||a->phase!=PP_NONE||!snap_equal(a,&r->current)){outcome(out,PP_POISONED,0,0);return PP_POISONED;}
 code=enter(r,a,&x,0);if(code){outcome(out,code,0,0);return code;}r->used=1;
 code=event(r,&x,KP_RO_PAGE_RESERVE,0,0);
 if(code){end=leave(r);outcome(out,code?code:end,0,r->current.retirement_fault);return code?code:end;}
 r->original.cap=x.cap;r->original.page=r->current.page;r->original.registry_state=PP_EMPTY;
 p=av_malloc(4096);
 if(!p){
  /* Genuine native NULL cause survives refused/panicked rollback. */
  r->cleanup_remaining-=8;
  code=event(r,&x,KP_RO_PAGE_ROLLBACK_NULL,KP_RO_REAL_NULL,0);
  end=leave(r);outcome(out,code?code:end,-12,r->current.retirement_fault);return code?code:end;
 }
 r->original.page.root.pointer=(uintptr_t)p;r->original.registry_state=PP_ALLOCATED;
 code=event(r,&x,KP_RO_PAGE_OBSERVE,0,(uintptr_t)p);
 if(!code)code=event(r,&x,KP_RO_PAGE_COMMIT,0,(uintptr_t)p);
 end=leave(r);if(!code)code=end;outcome(out,code,0,r->current.retirement_fault);return code;
}
NOINLINE uint32_t pp_finish(PPRegistry *r,const PPSnapshot *a,KPRoOutcomeV1 *out) {
 KPRoExecV1 x;uint32_t code,end;uintptr_t pointer;
 if(!r||!a||!out)return PP_POISONED;
 if(r->busy){outcome(out,PP_BUSY,0,0);return PP_BUSY;}
 if(!snap_equal(a,&r->current)||r->quarantined){outcome(out,PP_POISONED,0,0);return PP_POISONED;}
 if(r->current.phase==PP_DEAD||r->current.phase==PP_PENDING_DEBT||r->physical_dead||r->current.phase==PP_RETIRED||r->current.phase==PP_NONE){
  code=r->current.pinned?PP_POISONED:PP_OK;outcome(out,code,0,r->current.retirement_fault);return code;
 }
 if(r->cleanup_remaining<8){outcome(out,PP_POISONED,0,0);return PP_POISONED;}
 code=enter(r,a,&x,1);if(code){outcome(out,code,0,0);return code;}r->cleanup_remaining-=8;
 pointer=r->original.page.root.pointer;
 if((r->current.phase!=PP_ALLOCATED&&r->current.phase!=PP_LIVE)||!pointer||
 pointer!=r->current.page.root.pointer||r->current.page.root.request!=4096||
 r->original.page.root.allocation_serial!=r->current.page.root.allocation_serial||
 r->original.page.page_serial!=r->current.page.page_serial) {
  quarantine(r);end=leave(r);outcome(out,PP_POISONED,0,end);return PP_POISONED;
 }
 r->original.page=r->current.page;x.page_journal=r->original;
 /* Diagnostic poison before free. No page reads/writes after this free. */
 memset((void *)pointer,0xA5,4096);av_free((void *)pointer);
 r->physical_dead=1;r->free_count++;r->original.physical_dead=1;r->original.registry_state=PP_DEAD;r->original.phase=KP_RO_PAGE_FREE_ACK;
 x.page_journal.phase=KP_RO_PAGE_FREE_ACK;x.page_journal.physical_dead=1;
 code=event(r,&x,KP_RO_PAGE_FREE_ACK,0,pointer);end=leave(r);if(!code)code=end;
 outcome(out,code,0,r->current.retirement_fault);return code;
}
uint32_t pp_readback(const PPRegistry *r,const KPRoCapV1 *cap,PPSnapshot *s,PPStats *st) {
 if(!r||!cap||!s||!st||!cap_equal(cap,&r->current.cap))return PP_POISONED;
 if(r->busy)return PP_BUSY;
 *s=r->current;memset(st,0,sizeof(*st));st->original_pointer=r->original.page.root.pointer;
 st->free_count=r->free_count;st->cleanup_remaining=r->cleanup_remaining;st->last_frame=r->last_frame;
 st->busy=r->busy;st->physical_dead=r->physical_dead;st->quarantined=r->quarantined;st->used=r->used;return PP_OK;
}
uint32_t pp_lookup(const PPRegistry *r,const KPRoCapV1 *cap,uintptr_t p) {
 if(!r||!cap||r->busy||!cap_equal(cap,&r->current.cap)||r->quarantined||r->physical_dead)return 0;
 return p&&p==r->original.page.root.pointer&&p==r->current.page.root.pointer&&
 (r->current.phase==PP_ALLOCATED||r->current.phase==PP_LIVE);
}
NOINLINE uint32_t pp_scrub_stack(uintptr_t old,uint64_t *bounds) {
 volatile unsigned char bytes[65536];size_t i;uintptr_t lo=(uintptr_t)&bytes[0],hi=lo+sizeof(bytes);
 for(i=0;i<sizeof(bytes);i++)bytes[i]=0xCD;
 if(bounds){bounds[0]=lo;bounds[1]=hi;}return old>=lo&&old+sizeof(KPRoExecV1)<=hi;
}
void pp_layout(uint64_t *o,uint32_t n) {
 uint64_t v[]={sizeof(KPRoCapV1),sizeof(KPRoPageAnchorV1),sizeof(KPRoWorkV1),sizeof(KPRoExecV1),
 sizeof(KPRoPageJournalV1),sizeof(KPRoPageStorageV1),sizeof(PPSnapshot),sizeof(PPRequest),sizeof(PPBridge),sizeof(PPRegistry),sizeof(PPStats),
 offsetof(PPSnapshot,page),offsetof(PPSnapshot,work),offsetof(PPSnapshot,remaining_ops),offsetof(PPRegistry,original),offsetof(PPRegistry,busy)};
 if(o&&n==sizeof(v)/sizeof(v[0]))memcpy(o,v,sizeof(v));
}
