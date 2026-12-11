/* GPL-3.0-only. Explicit callback ownership and original native allocators. */
#include "tx_priv.h"
#include "libavutil/error.h"
#include <string.h>
#include <limits.h>
#include <windows.h>
#include <stdlib.h>
void kpt_test_configure(void){SetErrorMode(SEM_FAILCRITICALERRORS|SEM_NOGPFAULTERRORBOX);_set_abort_behavior(0,_WRITE_ABORT_MSG|_CALL_REPORTFAULT);}

typedef char kpt_x64[(sizeof(uintptr_t)==8&&sizeof(size_t)==8)?1:-1];
typedef char kpt_event_size[(sizeof(KPTEventV2)==208)?1:-1];
typedef char kpt_footer_size[(sizeof(KPTFooterV2)==120)?1:-1];
typedef char kpt_context_size[(sizeof(AVTXContext)==320&&offsetof(AVTXContext,kp_scope)==160)?1:-1];
typedef char kpt_ticket_size[(sizeof(KPTTicketV2)==96)?1:-1];

#ifdef KPT_VERIFY
typedef struct Tracked {void*p;size_t n;} Tracked;
static Tracked tracked[8192];
static KPTNativeStats stats;
static int choice;
static void track_add(void*p,size_t n){if(!p)return;for(unsigned i=0;i<8192;i++)if(!tracked[i].p){tracked[i]=(Tracked){p,n};stats.physical+=n;stats.live++;stats.allocations++;if(stats.physical>stats.peak)stats.peak=stats.physical;return;}abort();}
static void track_remove(void*p){if(!p)return;for(unsigned i=0;i<8192;i++)if(tracked[i].p==p){stats.physical-=tracked[i].n;stats.live--;stats.frees++;tracked[i]=(Tracked){0};return;}abort();}
void kpt_test_reset_stats(void){if(stats.live)abort();memset(&stats,0,sizeof(stats));memset(tracked,0,sizeof(tracked));choice=0;}
void kpt_test_stats(KPTNativeStats*out){*out=stats;}
void kpt_test_choice(int n){choice=n;}
int kpt_test_mode(void){return choice;}
void kpt_observe_identity(int retry){if(retry)stats.identity_after_retry++;}
void kpt_observe_reset(int cleared){if(cleared)stats.reset_cleared++;}
void kpt_observe_collision(void){stats.collision_prevented++;}
void kpt_observe_boundary(int ok){stats.boundary_seen++;if(ok)stats.boundary_ok++;}
int kpt_test_filter(AVTXContext*s,int type,int len,uint64_t flags,const char*name){
    if(!s->kp_scope.callback)return 0;
    if((choice==1||choice==5)&&s->type==AV_TX_FLOAT_MDCT&&type==AV_TX_FLOAT_FFT&&len==512){
        if(flags&FF_TX_PRESHUFFLE)return choice==1;
        return strcmp(name,"fft_inplace_float_c")!=0;
    }
    /* Prefer generic MDCT and compound FFT candidates to observe real retries. */
    if(choice==2){
        if(type==AV_TX_FLOAT_MDCT)return strcmp(name,"mdct_inv_float_c")&&strcmp(name,"mdct_fwd_float_c");
        if(type==AV_TX_FLOAT_FFT&&s->type==AV_TX_FLOAT_FFT&&s->len==60&&len==20&&(flags&FF_TX_PRESHUFFLE))return 1;
        if(type==AV_TX_FLOAT_FFT&&strstr(name,"pfa")&&!strstr(name,"avx"))return 0;
    }
    return 0;
}
#else
static void track_add(void*p,size_t n){(void)p;(void)n;}
static void track_remove(void*p){(void)p;}
void kpt_test_reset_stats(void){}
void kpt_test_stats(KPTNativeStats*out){memset(out,0,sizeof(*out));}
void kpt_test_choice(int n){(void)n;}
int kpt_test_mode(void){return 0;}
void kpt_observe_identity(int retry){(void)retry;}
void kpt_observe_reset(int n){(void)n;}
void kpt_observe_collision(void){}
void kpt_observe_boundary(int n){(void)n;}
int kpt_test_filter(AVTXContext*s,int t,int l,uint64_t f,const char*n){return 0;}
#endif

static size_t physical(size_t logical){if(!logical||logical>SIZE_MAX-7-sizeof(KPTFooterV2))return 0;size_t n=((logical+7)&~(size_t)7)+sizeof(KPTFooterV2);return n<=8u*1024u*1024u?n:0;}
static KPTFooterV2 *footer(void*p,size_t logical){return (KPTFooterV2*)((char*)p+((logical+7)&~(size_t)7));}
static KPTSourceV2 source(const KPTScopeV2*s){KPTSourceV2 x={sizeof(x),KPT_VERSION,s->callback,s->ledger,s->generation,s->nonce,s->parent};return x;}
KPTEventV2 kpt_event(const KPTScopeV2*s,uint32_t action){KPTEventV2 e={0};e.size=sizeof(e);e.version=KPT_VERSION;e.action=action;if(s){e.generation=s->generation;e.nonce=s->nonce;e.parent=s->parent;e.tree=s->tree;e.array=s->array;e.occupant=s->occupant;e.attempt=s->attempt;e.index=s->index;e.role=s->role;}return e;}
uint32_t kpt_emit(const KPTScopeV2*s,KPTEventV2*e,KPTReplyV2*r){memset(r,0,sizeof(*r));r->size=sizeof(*r);r->version=KPT_VERSION;if(!s||!s->callback)return 0;uint32_t code=s->callback(s->ledger,e,r);if(r->size!=sizeof(*r)||r->version!=KPT_VERSION)return 1;return code||r->status;}
void kpt_fault(const KPTScopeV2*s,uint32_t reason){if(!s||!s->callback)return;KPTEventV2 e=kpt_event(s,KPT_FAULT);KPTReplyV2 r;e.flags=reason;kpt_emit(s,&e,&r);}
int kpt_healthy(const KPTScopeV2*s){if(!s||!s->callback)return 1;KPTEventV2 e=kpt_event(s,KPT_CHECK);KPTReplyV2 r;return !kpt_emit(s,&e,&r);}
KPTScopeV2 kpt_root_begin(const KPTSourceV2*src,uint32_t role,uint32_t slot,uint64_t element,uintptr_t pointer,KPTShapeV2 shape){
    KPTScopeV2 s={0};if(!src||src->size!=sizeof(*src)||src->version!=KPT_VERSION||!src->callback)return s;
    s.size=sizeof(s);s.version=KPT_VERSION;s.callback=src->callback;s.ledger=src->ledger;s.generation=src->generation;s.nonce=src->nonce;s.parent=src->parent;s.role=role;
    KPTEventV2 e=kpt_event(&s,KPT_ROOT_BEGIN);KPTReplyV2 r;e.start_nb=slot;e.element_serial=element;e.pointer=pointer;e.shape=shape;
    if(kpt_emit(&s,&e,&r)){s.callback=NULL;return s;}s.tree=r.tree;s.occupant=r.occupant;return s;
}
int kpt_root_finish(KPTScopeV2*s,int ret,int publish){if(!s->callback)return ret;KPTEventV2 e=kpt_event(s,publish?KPT_ROOT_PUBLISH:KPT_ROOT_END);KPTReplyV2 r;e.native_return=ret;if(kpt_emit(s,&e,&r))return r.result.native_return<0?r.result.native_return:AVERROR(ENOMEM);return ret;}
KPTCall kpt_call_begin(KPTScopeV2*s,int nb,KPTShapeV2 shape){KPTCall c={0,s->attempt,nb,1,shape};if(!s->callback)return c;KPTEventV2 e=kpt_event(s,KPT_CALL_BEGIN);KPTReplyV2 r;e.start_nb=nb;e.shape=shape;if(kpt_emit(s,&e,&r)){c.allowed=0;return c;}c.id=r.attempt;return c;}
int kpt_call_end(KPTScopeV2*s,KPTCall*c,int ret){if(!s->callback)return ret;KPTEventV2 e=kpt_event(s,KPT_CALL_END);KPTReplyV2 r;e.attempt=c->id;e.parent_attempt=c->parent;e.start_nb=c->start_nb;e.native_return=ret;e.shape=c->shape;if(kpt_emit(s,&e,&r))return r.result.native_return<0?r.result.native_return:AVERROR(ENOMEM);return r.result.native_return;}
int kpt_candidate_begin(AVTXContext*s,KPTCall*c,uint32_t cd){if(!s->kp_scope.callback)return 0;KPTEventV2 e=kpt_event(&s->kp_scope,KPT_CAND_BEGIN);KPTReplyV2 r;e.parent_attempt=c->id;e.start_nb=c->start_nb;e.shape=c->shape;e.shape.codelet=cd;e.child_array=s->sub?kpt_footer_serial(s->sub,4*sizeof(*s->sub)):0;if(kpt_emit(&s->kp_scope,&e,&r))return AVERROR(ENOMEM);s->kp_scope.occupant=r.occupant;s->kp_scope.attempt=r.attempt;return 0;}
int kpt_candidate_end(KPTScopeV2*s,int ret){if(!s->callback||!s->attempt)return ret;KPTEventV2 e=kpt_event(s,KPT_CAND_END);KPTReplyV2 r;e.native_return=ret;int bad=kpt_emit(s,&e,&r);if(!bad||r.attempt==s->attempt)s->attempt=0;return bad?(r.result.native_return<0?r.result.native_return:AVERROR(ENOMEM)):ret;}
int kpt_after_init(AVTXContext*s,int ret){if(!s->kp_scope.callback)return ret;KPTEventV2 e=kpt_event(&s->kp_scope,KPT_AFTER_INIT);KPTReplyV2 r;e.native_return=ret;e.shape.map_dir=s->map_dir;e.serial=s->kp_map.serial;if(kpt_emit(&s->kp_scope,&e,&r))return AVERROR(ENOMEM);
#ifdef KPT_VERIFY
    if(ret>=0&&(r.flags&KPT_TEST_REFUSE_CAND))return AVERROR(EINVAL);
#endif
    return ret;
}
void kpt_reset_done(AVTXContext*s){if(!s->kp_scope.callback||!s->kp_scope.occupant)return;KPTEventV2 e=kpt_event(&s->kp_scope,KPT_RESET);KPTReplyV2 r;e.child_array=s->sub?kpt_footer_serial(s->sub,4*sizeof(*s->sub)):0;e.shape.map_dir=s->map_dir;e.logical=s->kp_map.serial|s->kp_exp.serial|s->kp_tmp.serial;if(kpt_emit(&s->kp_scope,&e,&r))kpt_fault(&s->kp_scope,1004);}
static void describe(KPTEventV2*e,const KPTFooterV2*f){e->kind=f->kind;e->serial=f->serial;e->created_occupant=f->created_occupant;e->logical=f->logical;e->physical=f->physical;e->attempt=f->creation_attempt;}
static void write_footer(void*p,KPTScopeV2*s,uint32_t kind,uint64_t serial,size_t n){KPTFooterV2*f=footer(p,n);memset(f,0,sizeof(*f));f->size=sizeof(*f);f->version=KPT_VERSION;f->kind=kind;f->index=s->index;f->source=source(s);f->tree=s->tree;f->parent_array=s->array;f->created_occupant=s->occupant;f->creation_attempt=s->attempt;f->serial=serial;f->logical=n;f->physical=physical(n);}
static int release(KPTScopeV2*s,void*p,size_t n){
    if(!p)return 1;if(!s->callback){av_free(p);return 1;}KPTFooterV2 f=*footer(p,n);
    if(f.size!=sizeof(f)||f.version!=KPT_VERSION||f.logical!=n||f.physical!=physical(n))return 0;
    KPTEventV2 e=kpt_event(s,KPT_PREFREE);KPTReplyV2 r;describe(&e,&f);e.pointer=(uintptr_t)p;if(kpt_emit(s,&e,&r))return 0;
    track_remove(p);av_free(p);e.action=KPT_CREDIT;kpt_emit(s,&e,&r);return 1;
}
static void *allocate(KPTScopeV2*s,uint32_t kind,size_t n,int zero,uint64_t*serial){
    if(!s->callback)return zero?av_mallocz(n):av_malloc(n);size_t phys=physical(n);if(!phys){kpt_fault(s,100);return NULL;}
    KPTEventV2 e=kpt_event(s,KPT_RESERVE);KPTReplyV2 r;e.kind=kind;e.logical=n;e.physical=phys;if(kpt_emit(s,&e,&r))return NULL;uint64_t id=r.serial;int fail=0;
#ifdef KPT_VERIFY
    stats.calls++;fail=!!(r.flags&KPT_TEST_NULL);
#endif
    void*p=fail?NULL:(zero?av_mallocz(phys):av_malloc(phys));e.serial=id;e.created_occupant=s->occupant;
    if(!p){e.action=KPT_NULL;e.native_return=AVERROR(ENOMEM);e.origin=KPT_NATIVE;kpt_emit(s,&e,&r);e.action=KPT_ROLLBACK;kpt_emit(s,&e,&r);return NULL;}
    track_add(p,phys);write_footer(p,s,kind,id,n);e.pointer=(uintptr_t)p;e.action=KPT_RETURNED;int ok=!kpt_emit(s,&e,&r);e.action=KPT_COMMIT;if(ok)ok=!kpt_emit(s,&e,&r);
    if(!ok){release(s,p,n);return NULL;}*serial=id;return p;
}
static void **buffer_pointer(AVTXContext*s,uint32_t kind){return kind==KPT_MAP?(void**)&s->map:kind==KPT_EXP?(void**)&s->exp:(void**)&s->tmp;}
static KPTDescriptorTaggedV2 *buffer_descriptor(AVTXContext*s,uint32_t kind){return kind==KPT_MAP?&s->kp_map:kind==KPT_EXP?&s->kp_exp:&s->kp_tmp;}
int kpt_buffer_alloc(AVTXContext*s,uint32_t kind,size_t n,int zero){void**target=buffer_pointer(s,kind);KPTDescriptorTaggedV2*d=buffer_descriptor(s,kind);
    if(s->kp_scope.callback&&(*target||d->serial)){kpt_observe_collision();kpt_fault(&s->kp_scope,101);return 0;}
    if(!s->kp_scope.callback){void*p=zero?av_mallocz(n):av_malloc(n);*target=p;return p!=NULL;}
    uint64_t serial=0;void*p=allocate(&s->kp_scope,kind,n,zero,&serial);if(!p)return 0;*target=p;if(s->kp_scope.callback)*d=(KPTDescriptorTaggedV2){n,serial,kind==KPT_MAP?1u:0u,0};return 1;
}
int kpt_buffer_array(AVTXContext*s,uint32_t kind,size_t count,size_t size,int zero){if(size&&count>SIZE_MAX/size){kpt_fault(&s->kp_scope,102);return 0;}return kpt_buffer_alloc(s,kind,count*size,zero);}
void kpt_buffer_free(AVTXContext*s,uint32_t kind){void**p=buffer_pointer(s,kind);KPTDescriptorTaggedV2*d=buffer_descriptor(s,kind);if(!*p){memset(d,0,sizeof(*d));return;}if(release(&s->kp_scope,*p,d->logical)){*p=NULL;memset(d,0,sizeof(*d));}}
void *kpt_array_alloc(KPTScopeV2*s,KPTCall*c,size_t n){KPTScopeV2 call=*s;call.attempt=c->id;uint64_t id=0;return allocate(&call,KPT_ARRAY,n,1,&id);}
void kpt_array_nodes(KPTScopeV2*s,void*base){if(!s->callback)return;uint64_t id=kpt_footer_serial(base,4*sizeof(AVTXContext));for(unsigned i=0;i<4;i++){AVTXContext*x=(AVTXContext*)base+i;x->kp_scope=*s;x->kp_scope.array=id;x->kp_scope.index=i;x->kp_scope.occupant=0;x->kp_scope.attempt=0;}}
void kpt_array_free(KPTScopeV2*s,void**p){if(!*p)return;if(release(s,*p,4*sizeof(AVTXContext)))*p=NULL;}
void kpt_root_free(KPTScopeV2*s,void**p){if(!*p)return;if(!s->callback){av_freep(p);return;}KPTScopeV2 boot=*s;KPTFooterV2 f=*footer(*p,4*sizeof(AVTXContext));boot.array=f.parent_array;boot.index=f.index;boot.occupant=f.created_occupant;boot.attempt=0;kpt_array_free(&boot,p);kpt_root_finish(&boot,0,0);}
uint64_t kpt_footer_serial(void*p,size_t n){return p?footer(p,n)->serial:0;}
void *kpt_match_realloc(KPTScopeV2*s,KPTCall*c,void*p,unsigned*cap,size_t demand,uint64_t*id){
    if(!s->callback)return av_fast_realloc(p,cap,demand);
    /* A live list requires its exact retained request. Capacity0 after NULL
     * is a cleanup-only convention; QUERY for free resolves that old request. */
    KPTScopeV2 call=*s;call.attempt=c->id;KPTEventV2 query=kpt_event(&call,KPT_MATCH_QUERY);KPTReplyV2 checked;
    query.kind=KPT_MATCH;query.serial=*id;query.pointer=(uintptr_t)p;query.logical=*cap;
    if(kpt_emit(&call,&query,&checked)||checked.serial!=*cap)return NULL;
    if(demand<=*cap)return p;
    size_t n=demand+demand/16+32;if(n>8u*1024u*1024u)n=8u*1024u*1024u;if(n<demand){kpt_fault(s,103);return NULL;}
    KPTEventV2 e=kpt_event(&call,KPT_RESERVE);KPTReplyV2 r;e.kind=KPT_MATCH;e.logical=n;e.physical=physical(n);e.predecessor=*id;e.pointer=(uintptr_t)p;if(!e.physical||kpt_emit(&call,&e,&r))return NULL;uint64_t next=r.serial;int fail=0;
#ifdef KPT_VERIFY
    stats.calls++;fail=!!(r.flags&KPT_TEST_NULL)||(choice==6&&p!=NULL);
#endif
    uintptr_t old=(uintptr_t)p;size_t old_n=*cap;int tracked_result=0;void*q;
#ifdef KPT_VERIFY
    if(choice==4&&old&&!fail){
        q=av_realloc(NULL,e.physical);
        if(q){track_add(q,e.physical);memcpy(q,(void*)old,old_n<n?old_n:n);track_remove((void*)old);av_free((void*)old);tracked_result=1;stats.forced_moves++;}
    }else
#endif
    q=fail?NULL:av_realloc(p,e.physical);
    e.serial=next;e.created_occupant=call.occupant;
    if(!q){e.pointer=0;e.action=KPT_NULL;e.native_return=AVERROR(ENOMEM);e.origin=KPT_NATIVE;kpt_emit(&call,&e,&r);e.action=KPT_ROLLBACK;kpt_emit(&call,&e,&r);*cap=0;return NULL;}
    if(!tracked_result){if(old)track_remove((void*)old);track_add(q,e.physical);}
#ifdef KPT_VERIFY
    stats.reallocs++;if(old){if(old==(uintptr_t)q)stats.same++;else stats.moved++;}
#endif
    write_footer(q,&call,KPT_MATCH,next,n);e.pointer=(uintptr_t)q;e.action=KPT_RETURNED;int ok=!kpt_emit(&call,&e,&r);e.action=KPT_COMMIT;if(ok)ok=!kpt_emit(&call,&e,&r);
    if(e.predecessor){e.action=KPT_CONSUME;kpt_emit(&call,&e,&r);}
    *id=next;*cap=(unsigned)n;(void)old_n;(void)ok;return q; /* actual successor survives every accounting refusal */
}
void kpt_match_free(KPTScopeV2*s,KPTCall*c,void*p,uint64_t*id){if(!p)return;KPTScopeV2 call=*s;call.attempt=c->id;size_t n=call.callback?0:0;if(call.callback){/* footer request comes from the known ticket query, not retired storage */KPTEventV2 e=kpt_event(&call,KPT_QUERY);KPTReplyV2 r;e.serial=*id;e.pointer=(uintptr_t)p;if(kpt_emit(&call,&e,&r))return;n=(size_t)r.serial;}if(release(&call,p,n))*id=0;}
void *kpt_conversion_alloc(KPTScopeV2*s,KPTCall*c,size_t n,uint64_t*id){KPTScopeV2 call=*s;return allocate(&call,KPT_CONVERT,n,0,id);}
void kpt_conversion_free(KPTScopeV2*s,KPTCall*c,void*p,uint64_t*id){KPTCall own={0};own.id=s->attempt;kpt_match_free(s,&own,p,id);}

void kpt_sizes(uint32_t*out,uint32_t n){uint32_t v[]={sizeof(KPTSourceV2),sizeof(KPTScopeV2),sizeof(KPTDescriptorV2),sizeof(KPTDescriptorTaggedV2),sizeof(KPTResultV2),sizeof(KPTShapeV2),sizeof(KPTEventV2),sizeof(KPTReplyV2),sizeof(KPTFooterV2),sizeof(KPTTicketV2),sizeof(KPTNodeV2),sizeof(KPTAttemptV2),sizeof(KPTRootV2),sizeof(KPTRequestStateV2),sizeof(KPTCodeletAuthorityV2),sizeof(KPTRoleV2),sizeof(KPTTransitionV2),sizeof(KPTCommonInputV2),sizeof(KPTCommonPayloadV2),sizeof(AVTXContext),offsetof(AVTXContext,kp_scope),offsetof(AVTXContext,len),offsetof(AVTXContext,inv),offsetof(AVTXContext,map),offsetof(AVTXContext,exp),offsetof(AVTXContext,tmp),offsetof(AVTXContext,sub),offsetof(AVTXContext,fn),offsetof(AVTXContext,nb_sub),offsetof(AVTXContext,opaque)};if(n>=sizeof(v)/sizeof(*v))memcpy(out,v,sizeof(v));}

int kpt_test_work(const KPTSourceV2*owner,uint32_t role,unsigned steps){
    if(role!=7||steps<1||steps>3)return AVERROR(EINVAL);
    KPTShapeV2 shape={AV_TX_FLOAT_MDCT,960,1,0,FF_TX_ALIGNED|FF_TX_OUT_OF_PLACE,KPT_NONE,av_get_cpu_flags()};
    KPTScopeV2 s=kpt_root_begin(owner,role,0,0,0,shape);if(!s.callback)return AVERROR(ENOMEM);
    KPTCall c=kpt_call_begin(&s,0,shape);if(!c.allowed){kpt_root_finish(&s,AVERROR(ENOMEM),0);return AVERROR(ENOMEM);}
    void*p=NULL;unsigned cap=0;uint64_t id=0;int ok=1;
    for(unsigned i=0;i<steps;i++){void*q=kpt_match_realloc(&s,&c,p,&cap,(1+3*i)*16,&id);if(!q){ok=0;break;}p=q;if(!kpt_healthy(&s)){ok=0;break;}}
    kpt_match_free(&s,&c,p,&id);int ret=kpt_call_end(&s,&c,ok?AVERROR(ENOSYS):AVERROR(ENOMEM));
    int end=kpt_root_finish(&s,ret,0);return ok&&end!=AVERROR(ENOMEM)?0:AVERROR(ENOMEM);
}
int kpt_test_numeric(void*ctx,void*function,int inv,int len){
    AVTXContext*other=NULL;av_tx_fn fn=NULL;int ret=av_tx_init(&other,&fn,AV_TX_FLOAT_MDCT,inv,len,NULL,0);if(ret<0)return ret;
    size_t bytes=(size_t)len*4*sizeof(float);float*a=av_mallocz(bytes),*b=av_mallocz(bytes),*x=av_mallocz(bytes),*y=av_mallocz(bytes);
    if(!a||!b||!x||!y){ret=AVERROR(ENOMEM);goto done;}
    for(int i=0;i<len*2;i++)a[i]=b[i]=(float)(((i*37+11)%127)-63)/64.0f;
    ((av_tx_fn)function)((AVTXContext*)ctx,x,a,sizeof(float));fn(other,y,b,sizeof(float));
    ret=memcmp(x,y,(size_t)len*sizeof(float))?1:0;
done:av_free(a);av_free(b);av_free(x);av_free(y);av_tx_uninit(&other);return ret;
}

uint32_t kpt_test_event(const KPTSourceV2*s,const KPTEventV2*e,KPTReplyV2*r){if(!s||s->size!=sizeof(*s)||s->version!=KPT_VERSION||!s->callback||!e||!r)return 1;r->size=sizeof(*r);r->version=KPT_VERSION;return s->callback(s->ledger,e,r);}
