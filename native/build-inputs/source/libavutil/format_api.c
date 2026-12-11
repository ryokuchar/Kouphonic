/* GPL-3.0-only. Utility-owned bounded format operations; no format back-call. */
#include "format_api.h"
typedef struct KPFormatScope {KPCapScope base;KPFormatDescriptor descriptor;uint64_t evidence[4];} KPFormatScope;
_Static_assert(sizeof(KPFormatScope)==480,"validated automatic utility scope");
static int kf_span(KPXOwner *o,const PPSnapshot *s,const void *p,size_t n){
 KPCapScope temp;memset(&temp,0,sizeof(temp));temp.owner=o;temp.snapshot=*s;
 return !p||overlap((uintptr_t)p,n,(uintptr_t)s,sizeof(*s))||kc_alias(&temp,&temp.snapshot.cap,p,n)||kp_owned_guard_v1((uintptr_t)p,n);
}
uint32_t kpx_util_format_outputs_v1(void *raw,const PPSnapshot *s,const void *a,size_t an,const void *b,size_t bn,const void *c,size_t cn){
 KPXOwner *o=raw;uint32_t code=PP_POISONED;if(!o||!s||!a||!b||!c||!an||!bn||!cn)return code;
 if(!try_lock(o))return PP_BUSY;
 if(known(o)&&o->owner_thread==GetCurrentThreadId()&&o->state==KPX_IDLE&&open_allowed(o)&&snap_equal(s,&o->page.current)&&cap_equal(&s->cap,&o->cap)&&
 !kf_span(o,s,a,an)&&!kf_span(o,s,b,bn)&&!kf_span(o,s,c,cn)&&!overlap((uintptr_t)a,an,(uintptr_t)b,bn)&&!overlap((uintptr_t)a,an,(uintptr_t)c,cn)&&!overlap((uintptr_t)b,bn,(uintptr_t)c,cn))code=PP_OK;
 unlock(o);return code;
}
uint32_t kpx_util_format_prepare_v1(void *raw,const PPSnapshot *s,uint32_t mode,uintptr_t parent,uintptr_t private_data,KPRoRefV1 *inout,KPFormatApplyReply *out,PPSnapshot *next){
 KPXOwner *o=raw;PPSnapshot expected,reply;PPRequest q;uint32_t code,bit=mode==7?1:2;uint64_t ops,bytes;KOState *p;KPRoRefV1 input;
 if(mode!=7&&mode!=8)return PP_POISONED;
 code=kpx_util_format_outputs_v1(raw,s,inout,16,out,80,next,336);if(code)return code;input=*inout;
 if(!try_lock(o))return PP_BUSY;
 if(o->local_fault||o->page.quarantined||o->page.physical_dead||!o->payload_initialized||s->phase!=PP_LIVE||s->borrow_active||
 !snap_equal(s,&o->page.current)||o->open_state!=2||!o->step_active||o->open_stage!=(mode==7?2:3)||o->open_parent!=parent||
 s->block!=(mode==7?4:7)||o->open_reserved&bit||!private_data!=(mode==7)||s->revision==UINT64_MAX){unlock(o);return PP_POISONED;}
 p=ko_state(o);if(input.slot!=(mode==7?1:2)||input.role!=1||!ko_ref(input,ko_reference(p,input.slot))||!ko_fields(p,input.slot)){unlock(o);return PP_POISONED;}
 expected=*s;ops=mode==7?296:96;bytes=mode==7?5504:2304;if(!debit(&expected,ops,bytes)){unlock(o);return PP_LIMIT;}expected.revision++;
 memset(&q,0,sizeof(q));memset(&reply,0,sizeof(reply));q.size=160;q.version=1;q.action=9;q.flags=mode==8;q.revision=s->revision;q.borrow_serial=s->borrow_serial;q.block=s->block;q.expected_page=s->page;q.debit_ops=parent;q.debit_bytes=private_data;
 o->state=KPX_ADVANCING;o->thread_id=GetCurrentThreadId();unlock(o);code=o->page.bridge.snapshot(o->page.bridge.context,&s->cap,&q,&reply);
 AcquireSRWLockExclusive(&o->gate);
 if(code==PP_POISONED&&snap_equal(s,&reply)){/* Authenticated clean foreign binding; original remains unchanged. */}
 else if(code||!snap_equal(&expected,&reply)){o->page.quarantined=1;o->local_fault=PP_POISONED;if(!code)code=PP_POISONED;}
 else{o->page.current=reply;o->open_reserved|=bit;*next=reply;}
 o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;
}
uint32_t kpx_util_format_abort_v1(void *raw,const PPSnapshot *s,uint32_t mode){
 KPXOwner *o=raw;uint32_t bit=mode==7?1:2;if(!o||!s||(mode!=7&&mode!=8))return PP_POISONED;
 /* Original cleanup retains its receipt through completion; no callbacks hold this gate. */
 AcquireSRWLockExclusive(&o->gate);
 if(!known(o)||o->owner_thread!=GetCurrentThreadId()||o->state!=KPX_IDLE||!snap_equal(s,&o->page.current)||!(o->open_reserved&bit)){unlock(o);return PP_POISONED;}
 o->open_reserved&=~bit;unlock(o);return PP_OK;
}
static void kf_current(KPFormatScope *f){AcquireSRWLockExclusive(&f->base.owner->gate);f->base.snapshot=f->base.owner->page.current;unlock(f->base.owner);}
static uint32_t kf_advance(KPFormatScope *f,uint32_t block){PPSnapshot next;uint32_t code;kf_current(f);code=kpx_util_advance_v1(f->base.owner,&f->base.snapshot,block,&next);if(!code)f->base.snapshot=next;return code;}
static uint32_t kf_owned(KPFormatScope *f,uint32_t op,uint32_t slot,uint32_t flags,KPRoRefV1 input,KPRoRefV1 *out,KPRoOutcomeV1 *result){kf_current(f);return kpx_util_owned_v1(f->base.owner,&f->base.snapshot,f->base.bridge,op,slot,flags,input,out,result);}
__declspec(dllexport) uint32_t kp_reqopt_apply_global_v1(const KPRoCapV1 *cap,void *format,KPRoRefV1 *inout,KPRoOutcomeV1 *result){
 KPCapScope *base;KPFormatScope *f;KPRoRefV1 residual={0},ignored={0},original;KPRoOutcomeV1 r;uint32_t code,i;const AVOption *options;
 code=kc_take(cap,7,&base);if(code)return code;f=(KPFormatScope *)base;
 if((uintptr_t)format!=f->descriptor.format||kc_alias(base,cap,inout,16)||kc_alias(base,cap,result,48)||overlap((uintptr_t)inout,16,(uintptr_t)f,sizeof(*f))||overlap((uintptr_t)result,48,(uintptr_t)f,sizeof(*f))||overlap((uintptr_t)inout,16,(uintptr_t)result,48)||f->descriptor.count!=70)return PP_POISONED;
 original=*inout;if(original.slot!=1||original.role!=1||!original.dictionary_serial)return PP_POISONED;
 options=f->descriptor.options;for(i=0;i<70;i++)if(!strncmp(options[i].name,"ignore_editlist",16)){outcome(result,5,0,0);return 5;}
 f->evidence[0]=70;f->evidence[1]=70;f->evidence[2]=1;
 code=kf_advance(f,5);if(code){outcome(result,code,0,0);return code;}
 memset(&r,0,sizeof(r));code=kf_owned(f,2,2,64,original,&residual,&r);
 if(code||r.native_code<0){if(r.size==48)*result=r;else outcome(result,code,0,0);return code;}
 code=kf_advance(f,6);if(code){outcome(result,code,0,0);return code;}
 code=kf_owned(f,3,1,0,original,&ignored,&r);*result=r;if(!code)*inout=residual;return code;
}
__declspec(dllexport) int kpx_util_bool_one_v1(const AVOption *,int *);
__declspec(dllexport) uint32_t kp_reqopt_apply_mov_bool_v1(const KPRoCapV1 *cap,void *format,void *private_data,KPRoRefV1 *inout,KPRoOutcomeV1 *result){
 KPCapScope *base;KPFormatScope *f;KPRoRefV1 ignored={0};KPRoOutcomeV1 r;const AVOption *found=NULL;uint32_t code,i;
 code=kc_take(cap,8,&base);if(code)return code;f=(KPFormatScope *)base;
 if((uintptr_t)format!=f->descriptor.format||(uintptr_t)private_data!=f->descriptor.private_data||kc_alias(base,cap,inout,16)||kc_alias(base,cap,result,48)||overlap((uintptr_t)inout,16,(uintptr_t)f,sizeof(*f))||overlap((uintptr_t)result,48,(uintptr_t)f,sizeof(*f))||overlap((uintptr_t)inout,16,(uintptr_t)result,48)||f->descriptor.count!=20||inout->slot!=2||inout->role!=1||!inout->dictionary_serial)return PP_POISONED;
 for(i=0;i<20;i++)if(!strncmp(f->descriptor.options[i].name,"ignore_editlist",16)){if(found){outcome(result,5,0,0);return 5;}found=f->descriptor.options+i;}
 if(!found||found->type!=AV_OPT_TYPE_BOOL||found->offset!=184||found->min!=0||found->max!=1||(uintptr_t)f->descriptor.cell!=(uintptr_t)private_data+184||kpx_util_bool_one_v1(found,f->descriptor.cell)<0||*f->descriptor.cell!=1){outcome(result,5,0,0);return 5;}
 f->evidence[0]=20;f->evidence[1]=18;f->evidence[2]=184;f->evidence[3]=1;
 code=kf_owned(f,3,2,0,*inout,&ignored,&r);*result=r;if(!code)memset(inout,0,sizeof(*inout));return code;
}
uint32_t kpx_util_format_apply_v2(void *raw,const PPSnapshot *s,KOBridge bridge,const KPFormatDescriptor *d,KPRoRefV1 *inout,KPFormatApplyReply *out,uint32_t *consumed){
 KPXOwner *o=raw;KPFormatScope f;uint32_t code,bit;
 if(!o||!s||!d||!inout||!out||!consumed||kc_scope||d->size!=64||d->version!=1||(d->kind!=7&&d->kind!=8)||!d->format||!d->klass||!d->options||!bridge.callback||bridge.context!=s->cap.ledger)return PP_POISONED;
 bit=d->kind==7?1:2;if(!try_lock(o))return PP_BUSY;
 if(o->state!=KPX_IDLE||o->owner_thread!=GetCurrentThreadId()||!known(o)||!open_allowed(o)||!snap_equal(s,&o->page.current)||!(o->open_reserved&bit)||s->block!=(d->kind==7?4:7)||
 kf_span(o,s,inout,16)||kf_span(o,s,out,80)||overlap((uintptr_t)inout,16,(uintptr_t)out,80)||overlap((uintptr_t)inout,16,(uintptr_t)d,64)||overlap((uintptr_t)out,80,(uintptr_t)d,64)||kf_span(o,s,consumed,4)||overlap((uintptr_t)consumed,4,(uintptr_t)d,64)||overlap((uintptr_t)consumed,4,(uintptr_t)inout,16)||overlap((uintptr_t)consumed,4,(uintptr_t)out,80)){unlock(o);return PP_POISONED;}
 o->open_reserved&=~bit;*consumed=1;memset(&f,0,sizeof(f));f.base.owner=o;f.base.snapshot=*s;f.base.bridge=bridge;f.base.owner_serial=o->owner_serial;f.base.thread=GetCurrentThreadId();f.base.operation=d->kind;f.descriptor=*d;unlock(o);
 kc_scope=&f.base;
 code=d->kind==7?kp_reqopt_apply_global_v1(&f.base.snapshot.cap,(void *)d->format,inout,&out->outcome):kp_reqopt_apply_mov_bool_v1(&f.base.snapshot.cap,(void *)d->format,(void *)d->private_data,inout,&out->outcome);
 memcpy(out->evidence,f.evidence,sizeof(f.evidence));kc_scope=NULL;return code;
}
/* Preserve the original private v1 calling convention for retained callers. */
uint32_t kpx_util_format_apply_v1(void *raw,const PPSnapshot *s,KOBridge bridge,const KPFormatDescriptor *d,KPRoRefV1 *inout,KPFormatApplyReply *out){
 uint32_t consumed=0;return kpx_util_format_apply_v2(raw,s,bridge,d,inout,out,&consumed);
}
uint32_t kpx_util_format_api_layout_v1(uint64_t *out,uint32_t n){const uint64_t v[8]={1,8,sizeof(KPFormatScope),__alignof(KPFormatScope),sizeof(KPFormatDescriptor),sizeof(KPFormatApplyReply),0,0};if(!out||n!=8)return PP_POISONED;memcpy(out,v,sizeof(v));return 0;}
uint32_t kpx_util_open_authorize_url_v1(void *raw,const PPSnapshot *s,uintptr_t parent,KOStep callback,const KPFormatUrlOwnerV1 *url,uintptr_t avio,KOOpenTicket *out){
 KPXOwner *o=raw;KPFormatOpenAuth auth;PPRequest q;PPSnapshot reply;uint32_t code;
 if(!o||!s||!parent||!callback||!url||!out||!avio)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)||o->owner_thread!=GetCurrentThreadId()||o->open_state||o->state!=KPX_IDLE||o->local_fault||o->page.quarantined||s->borrow_active||s->block!=2||s->phase!=PP_LIVE||!snap_equal(s,&o->page.current)||o->open_next==UINT64_MAX){unlock(o);return PP_POISONED;}
 if(!o->payload_initialized||ko_reference(ko_state(o),0).dictionary_serial!=1||!ko_fields(ko_state(o),0)){unlock(o);return PP_POISONED;}
 memset(&auth,0,sizeof(auth));auth.step=callback;auth.url=*url;auth.serial=o->open_next+1;auth.avio=avio;
 memset(&q,0,sizeof(q));memset(&reply,0,sizeof(reply));q.size=160;q.version=1;q.action=10;q.block=s->block;q.revision=s->revision;q.borrow_serial=s->borrow_serial;q.expected_page=s->page;q.debit_ops=parent;q.debit_bytes=(uintptr_t)&auth;
 o->state=KPX_ADVANCING;o->thread_id=GetCurrentThreadId();unlock(o);code=o->page.bridge.snapshot(o->page.bridge.context,&s->cap,&q,&reply);
 AcquireSRWLockExclusive(&o->gate);
 if(code==PP_POISONED&&snap_equal(s,&reply)){/* Canonical clean URL/source refusal. */}
 else if(code||!snap_equal(s,&reply)){o->page.quarantined=1;o->local_fault=PP_POISONED;if(!code)code=PP_POISONED;}
 else{o->open_serial=++o->open_next;o->open_parent=parent;o->open_callback=callback;o->open_context=s->cap.ledger;o->open_state=1;
 memset(out,0,sizeof(*out));out->size=136;out->version=1;out->owner_serial=o->owner_serial;out->serial=o->open_serial;out->parent=parent;out->thread=o->owner_thread;out->cap=s->cap;}
 o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;
}
