/* GPL-3.0-only. Included after the original utility lease implementation. */
#include "owned.h"
static KOState *ko_state(KPXOwner *o){return (KOState *)o->page.original.page.root.pointer;}
static const uint64_t ko_sizes[4]={2,16,16,16};
static int ko_ref(KPRoRefV1 a,KPRoRefV1 b){return a.dictionary_serial==b.dictionary_serial&&a.slot==b.slot&&a.role==b.role;}
static KPRoRefV1 ko_reference(KOState *s,uint32_t slot){KPRoRefV1 r={s->dictionaries[slot].serial,slot,s->dictionaries[slot].role};return r;}
static int ko_empty(KOState *s){uint32_t i;if(s->bytes||s->groups)return 0;for(i=0;i<12;i++)if(s->roots[i].request)return 0;return 1;}
/* Derive only an exact successful event or an explicit known refused cleanup.
 * Arbitrary callback errors/changed replies remain uncertain and quarantine. */
static int ko_expected(KOState *s,PPSnapshot *m,const KORequest *q,uint32_t cleanup,uint32_t status){
 uint32_t i,base=q->slot*4;KPRoRootV1 *r;KPRoDictV1 *d;
 if(q->slot>=3||s->sequence==UINT64_MAX||q->sequence!=s->sequence+1||
    (status!=PP_OK&&!(status==PP_CALLBACK&&cleanup&&(q->action==10||q->action==11))))return 0;
 d=&s->dictionaries[q->slot];
 if(q->action!=4&&!ko_ref(q->input,ko_reference(s,q->slot)))return 0;
 if(cleanup){if(q->action<10||q->action>12||!m->work.cleanup_steps)return 0;m->work.cleanup_steps--;}
 else{if(q->action<4||q->action>9||!debit(m,1,128))return 0;}
 if(m->revision==UINT64_MAX)return 0;m->revision++;
 if(q->action==4){
  if(d->state||s->created&(1u<<q->slot)||s->groups>=3||s->bytes>100||q->role!=q->slot||q->input.dictionary_serial||q->input.slot||q->input.role)return 0;
  for(i=0;i<3;i++)if(s->dictionaries[i].state==1)return 0;
  memset(d,0,sizeof(*d));d->serial=q->slot+1;d->entry_serial=q->slot+1;d->constructor_serial=s->cap.constructor_serial;d->slot=q->slot;d->role=q->slot;d->state=1;d->root_mask=15;
  for(i=0;i<4;i++){r=&s->roots[base+i];memset(r,0,sizeof(*r));r->allocation_serial=base+i+1;r->dictionary_serial=d->serial;r->entry_serial=d->entry_serial;r->request=ko_sizes[i];r->constructor_serial=s->cap.constructor_serial;r->state=1;r->kind=i+2;r->slot=q->slot;r->role=q->slot;r->temporary=i<2;}
  s->created|=1u<<q->slot;s->groups++;s->bytes+=50;if(s->peak<s->bytes)s->peak=s->bytes;
 }else if(q->action==8){
  if(d->state!=1)return 0;for(i=0;i<4;i++)if(s->roots[base+i].state!=3)return 0;
  d->state=3;for(i=0;i<4;i++)s->roots[base+i].temporary=0;
 }else if(q->action==9){
  if(q->slot!=2||d->state!=3||d->role!=2||s->dictionaries[1].state!=7)return 0;
  d->role=1;d->transfer_sequence=q->sequence;for(i=0;i<4;i++)s->roots[base+i].role=1;
 }else if(q->action==12){
  if(d->state!=1&&d->state!=3)return 0;for(i=0;i<4;i++)if(s->roots[base+i].request)return 0;
  d->state=7;d->header=0;d->root_mask=0;s->groups--;
 }else{
  if(q->row<base||q->row>=base+4)return 0;r=&s->roots[q->row];
  if(q->request!=r->request||q->kind!=r->kind||q->role!=d->role||!r->request)return 0;
  switch(q->action){
  case 5:if(r->state!=1||r->pointer||r->event_sequence||q->pointer||q->flags)return 0;r->event_sequence=q->sequence;break;
  case 6:if(r->state!=1||!r->event_sequence||!q->pointer||r->pointer||q->flags)return 0;
   for(i=0;i<12;i++)if(s->roots[i].request&&!s->roots[i].physical_dead&&s->roots[i].pointer==q->pointer)return 0;
   r->pointer=q->pointer;r->state=2;s->allocations++;if(q->row%4==2)d->header=q->pointer;break;
  case 7:if(r->state!=2||r->pointer!=q->pointer||q->flags)return 0;r->state=3;break;
  case 10:if(r->state!=1||r->pointer||q->pointer||!((q->flags==1&&r->event_sequence)||(q->flags==2&&!r->event_sequence)))return 0;
   if(status){r->state=6;}else{s->bytes-=r->request;r->request=0;r->state=7;r->temporary=0;}break;
  case 11:if((r->state!=2&&r->state!=3)||r->physical_dead||r->pointer!=q->pointer||!q->pointer||q->flags)return 0;
   r->physical_dead=1;s->frees++;if(status){r->state=4|(r->state==2?256:512);}else{s->bytes-=r->request;r->request=0;r->pointer=0;r->state=7;r->temporary=0;if(q->row%4==2)d->header=0;}break;
  default:return 0;
  }
 }
 s->sequence=q->sequence;if(status){s->fault=1;m->pinned=1;m->retirement_fault=PP_CALLBACK;}return 1;
}
typedef struct KOFrame {KPXOwner *owner;KOBridge bridge;KPRoExecV1 *exec;KOState *state;} KOFrame;
static uint32_t ko_rpc(KOFrame *f,KORequest *q,uint32_t cleanup,uint32_t physical_free){
 KOReply expected,reply;uint32_t code;
 memset(&expected,0,sizeof(expected));memset(&reply,0,sizeof(reply));expected.meter=f->owner->page.current;expected.payload=*f->state;
 if(physical_free){if(!kg_free(f->owner->owner_serial,q->input.dictionary_serial,q->row%4,q->pointer)){f->owner->page.quarantined=1;f->owner->local_fault=PP_POISONED;return PP_POISONED;}f->state->roots[q->row].physical_dead=1;f->state->frees++;}
 code=f->bridge.callback(f->bridge.context,&expected.meter.cap,q,cleanup,&reply);
 if(reply.outcome.size!=48||reply.outcome.version!=1||reply.outcome.status!=code||reply.outcome.native_code||reply.outcome.message!=(code?11:0)||reply.outcome.primary_kind!=(code?3:0)||reply.outcome.retirement_status!=code||reply.outcome.reserved||reply.outcome.causal_serial||reply.outcome.sequence!=reply.payload.sequence)goto uncertain;
 if(q->action==0){if(code||!snap_equal(&reply.meter,&expected.meter)||memcmp(&reply.payload,&expected.payload,sizeof(expected.payload)))goto uncertain;return PP_OK;}
 if(!ko_expected(&expected.payload,&expected.meter,q,cleanup,code)||!snap_equal(&reply.meter,&expected.meter)||memcmp(&reply.payload,&expected.payload,sizeof(expected.payload)))goto uncertain;
 f->owner->page.current=reply.meter;*f->state=reply.payload;return code;
uncertain:f->owner->page.quarantined=1;f->owner->local_fault=PP_POISONED;return PP_POISONED;
}
static uint32_t ko_event(KOFrame *f,uint32_t action,uint32_t slot,uint32_t row,uintptr_t pointer,uint32_t flags){
 KORequest q;uint32_t cleanup=action>=10;memset(&q,0,sizeof(q));q.size=sizeof(q);q.version=1;q.action=action;q.slot=slot;q.row=row;q.flags=flags;q.pointer=pointer;
 if(f->state->sequence==UINT64_MAX)return PP_POISONED;q.sequence=f->state->sequence+1;q.role=action==4?slot:f->state->dictionaries[slot].role;
 if(action!=4)q.input=ko_reference(f->state,slot);
 if(action==5||action==6||action==7||action==10||action==11){q.kind=f->state->roots[row].kind;q.request=f->state->roots[row].request;}
 return ko_rpc(f,&q,cleanup,action==11);
}
static int ko_intact(KOState *s,uint32_t slot){uint32_t i;for(i=0;i<4;i++){KPRoRootV1 *r=s->roots+slot*4+i;if(!r->request||r->state!=3||r->physical_dead||!r->pointer)return 0;}return 1;}
static int ko_fields(KOState *s,uint32_t slot){
 KPRoRootV1 *r=s->roots+4*slot;KPRoDictV1 *d=s->dictionaries+slot;
 if(d->state!=3||!ko_intact(s,slot)||d->header!=r[2].pointer)return 0;
 return kp_owned_dict_pack_v1(r[2].pointer,r[3].pointer,r[1].pointer,r[0].pointer,0);
}
static uint32_t ko_free(KOFrame *f,uint32_t slot){
 uint32_t i,code=0,next;KPRoRootV1 *r;KPRoDictV1 *d=f->state->dictionaries+slot;
 if(d->state==7||d->state==0)return PP_OK;
 if(d->state==3&&ko_intact(f->state,slot)&&!ko_fields(f->state,slot)){f->owner->page.quarantined=1;return PP_POISONED;}
 /* Saved original key/value/array/header. No field reads after their free. */
 {const uint32_t order[4]={1,0,3,2};for(i=0;i<4;i++){
  uint32_t row=slot*4+order[i];r=f->state->roots+row;if(!r->request)continue;
  if(r->physical_dead||r->state==6){code=PP_CALLBACK;continue;}
  if(r->pointer)next=ko_event(f,11,slot,row,r->pointer,0);
  else next=ko_event(f,10,slot,row,0,r->event_sequence?1:2);
  if(next&&!code)code=next;if(f->owner->page.quarantined)return code;
 }}
 if(!code)code=ko_event(f,12,slot,slot*4,0,0);kg_release_empty(f->owner->owner_serial,slot+1);return code;
}
static uint32_t ko_create(KOFrame *f,uint32_t slot,int *native){
 uint32_t i,code;void *p;
 if(!kg_reserve(f->owner->owner_serial,slot+1))return PP_LIMIT;
 code=ko_event(f,4,slot,slot*4,0,0);if(code){kg_release_empty(f->owner->owner_serial,slot+1);return code;}
 for(i=0;i<4;i++){
  uint32_t row=slot*4+i;code=ko_event(f,5,slot,row,0,0);if(code)return code;
  p=av_malloc((size_t)ko_sizes[i]);
  if(!p){*native=-12;code=ko_free(f,slot);return code;}
  /* Install physical protection before observe can publish this address. */
  if(!kg_observe(f->owner->owner_serial,slot+1,i,(uintptr_t)p)){f->state->roots[row].pointer=(uintptr_t)p;f->owner->page.quarantined=1;f->owner->local_fault=PP_POISONED;return PP_POISONED;}
  /* Preserve physical allocation before any fallible ownership callback. */
  code=ko_event(f,6,slot,row,(uintptr_t)p,0);if(code){f->state->roots[row].pointer=(uintptr_t)p;return code;}
  if(i==0)memcpy(p,"1",2);if(i==1)memcpy(p,"ignore_editlist",16);
  code=ko_event(f,7,slot,row,(uintptr_t)p,0);if(code)return code;
 }
 {KPRoRootV1 *r=f->state->roots+slot*4;if(!kp_owned_dict_pack_v1(r[2].pointer,r[3].pointer,r[1].pointer,r[0].pointer,1))return PP_POISONED;}
 return ko_event(f,8,slot,slot*4,0,0);
}
uint32_t kpx_util_owned_sizes_v1(uint64_t *out,uint32_t n){
 uint64_t v[8]={1,sizeof(KOState),sizeof(KORequest),sizeof(KOReply),sizeof(KPRoExecV1),0,0,50};
 if(!out||n!=8)return PP_POISONED;kp_owned_dict_sizes_v1(v+5);memcpy(out,v,sizeof(v));return PP_OK;
}
/* Only private output records may be written. All ranges use overflow-safe
 * overlap; valid/aligned accessible storage remains a caller precondition. */
static int ko_output_alias(KPXOwner *o,const PPSnapshot *s,KPRoRefV1 *out,KPRoOutcomeV1 *result,uint32_t live){
 uintptr_t a=(uintptr_t)out,b=(uintptr_t)result;uint32_t i;KOState *p;
 if(overlap(a,16,b,48)||overlap(a,16,(uintptr_t)o,sizeof(*o))||overlap(b,48,(uintptr_t)o,sizeof(*o))||overlap(a,16,(uintptr_t)s,sizeof(*s))||overlap(b,48,(uintptr_t)s,sizeof(*s)))return 1;
 if(!live)return 0;
 if(overlap(a,16,o->page.original.page.root.pointer,4096)||overlap(b,48,o->page.original.page.root.pointer,4096))return 1;
 if(o->open_state==2&&(overlap(a,16,o->open_frame,160)||overlap(b,48,o->open_frame,160)))return 1;
 if(o->payload_initialized){p=ko_state(o);for(i=0;i<12;i++)if(p->roots[i].pointer&&p->roots[i].request&&(overlap(a,16,p->roots[i].pointer,p->roots[i].request)||overlap(b,48,p->roots[i].pointer,p->roots[i].request)))return 1;}
 return 0;
}
uint32_t kpx_util_owned_v1(void *storage,const PPSnapshot *s,KOBridge bridge,uint32_t op,uint32_t destination,uint32_t flags,KPRoRefV1 input,KPRoRefV1 *out,KPRoOutcomeV1 *result){
 KPXOwner *o=storage;KOFrame f;KPRoExecV1 x;KORequest q;uint32_t code,end,cleanup=op==3,empty_free=op==3&&!flags&&!destination&&!input.dictionary_serial&&!input.slot&&!input.role;int native=0;KOState *p;
 if(!o||!s||!out||!result||!bridge.callback||bridge.context!=s->cap.ledger||destination>=3||op<1||op>4)return PP_POISONED;
 if(ko_output_alias(o,s,out,result,0))return PP_POISONED;
 if(!try_lock(o))return PP_BUSY;if(!known(o)||o->owner_thread!=GetCurrentThreadId()){unlock(o);return PP_POISONED;}
 if(o->state!=KPX_IDLE||!open_allowed(o)){unlock(o);return PP_BUSY;}
 if(o->local_fault||o->page.quarantined||o->page.physical_dead||!snap_equal(s,&o->page.current)||s->phase!=PP_LIVE){unlock(o);return PP_POISONED;}
 if(ko_output_alias(o,s,out,result,1)){unlock(o);return PP_POISONED;}
 p=ko_state(o);
 if(!empty_free&&!o->payload_initialized&&(op!=1||flags||destination||input.dictionary_serial||input.slot||input.role||s->block!=2)){unlock(o);return PP_POISONED;}

 if(op==1){if(flags||destination||input.dictionary_serial||input.slot||input.role||(o->payload_initialized&&(p->created&1))||s->block!=2){unlock(o);return PP_POISONED;}}
 if(op==2){if(input.slot>=3||!ko_ref(input,ko_reference(p,input.slot))||!ko_fields(p,input.slot)||
  !((input.slot==0&&destination==1&&!flags&&s->block==3)||(input.slot==1&&destination==2&&flags==64&&s->block==5))||p->created&(1u<<destination)){unlock(o);return PP_POISONED;}}
 if(op==3&&!empty_free){if(flags||!input.dictionary_serial||input.slot>=3||destination!=input.slot||!ko_ref(input,ko_reference(p,input.slot))){unlock(o);return PP_POISONED;}}
 if(op==4){if(flags||destination!=2||input.slot!=2||!ko_ref(input,ko_reference(p,2))||input.role!=2||p->dictionaries[1].state!=7||s->block!=6){unlock(o);return PP_POISONED;}}
 o->state=KPX_CALL;o->thread_id=GetCurrentThreadId();unlock(o);
 /* Prove the candidate payload callback against the immutable original host
  * bridge before any payload grant, initialization or physical allocation. */
 {PPRequest proof;PPSnapshot reply;memset(&proof,0,sizeof(proof));memset(&reply,0,sizeof(reply));
  proof.size=sizeof(proof);proof.version=1;proof.action=5;proof.flags=cleanup;
  proof.revision=s->revision;proof.borrow_serial=s->borrow_serial;proof.block=s->block;
  proof.expected_page=s->page;proof.debit_bytes=(uintptr_t)bridge.callback;
  code=o->page.bridge.snapshot(o->page.bridge.context,&s->cap,&proof,&reply);
  if(code||!snap_equal(s,&reply)){o->page.quarantined=1;o->local_fault=PP_POISONED;if(!code)code=PP_POISONED;goto done;}
 }
 if(empty_free){memset(out,0,sizeof(*out));code=PP_OK;goto done;}
 code=enter(&o->page,s,&x,cleanup);if(code)goto done;
 if(!o->payload_initialized){memset(p,0,sizeof(*p));p->cap=s->cap;p->enabled=1;o->payload_initialized=1;}
 f.owner=o;f.bridge=bridge;f.exec=&x;f.state=p;
 memset(&q,0,sizeof(q));q.size=sizeof(q);q.version=1;q.sequence=p->sequence;code=ko_rpc(&f,&q,cleanup,0);
 if(!code){
  if(op==1||op==2)code=ko_create(&f,destination,&native);
  if(op==3)code=ko_free(&f,input.slot);
  if(op==4)code=ko_event(&f,9,2,8,0,0);
 }
 end=leave(&o->page);if(!code)code=end;
 if(!code&&!native){if(op==3)memset(out,0,sizeof(*out));else *out=ko_reference(p,destination);}
done:outcome(result,code,native,o->page.current.retirement_fault);
 AcquireSRWLockExclusive(&o->gate);o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;
}

uint32_t kpx_util_owned_inspect_v1(void *storage,const PPSnapshot *s,uint64_t *out,uint32_t count){
 KPXOwner *o=storage;KOState *p;uint32_t i,mask=0;
 if(!o||!s||!out||count!=9)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)||o->state!=KPX_IDLE||o->owner_thread!=GetCurrentThreadId()||!o->payload_initialized||o->page.physical_dead||!snap_equal(s,&o->page.current)){unlock(o);return PP_POISONED;}
 p=ko_state(o);for(i=0;i<3;i++)if(p->dictionaries[i].state==3&&ko_fields(p,i))mask|=1u<<i;
 out[0]=p->bytes;out[1]=p->peak;out[2]=p->allocations;out[3]=p->frees;out[4]=p->groups;out[5]=p->created;out[6]=mask;out[7]=p->dictionaries[2].role;
 out[8]=p->roots[2].pointer&&p->roots[6].pointer&&p->roots[10].pointer&&p->roots[2].pointer!=p->roots[6].pointer&&p->roots[2].pointer!=p->roots[10].pointer&&p->roots[6].pointer!=p->roots[10].pointer;unlock(o);return PP_OK;
}
