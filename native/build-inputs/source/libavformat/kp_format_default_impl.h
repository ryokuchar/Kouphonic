/* GPL-3.0-only. Included after original Format Packet helpers in options.c.
 * Two finite records; callbacks outside the lock, full-value revalidation.
 * Cleared native index is not a credit: Rust retains refused original debt. */
#include "kp_format_default.h"
extern int kp_av_opt_defaults_without_dump_separator_v1(void *s);
typedef struct KPFormatDefaultRowV1 {
    KPFormatDefaultOwnerV1 owner;
    uintptr_t child;
    uint32_t key, committed;
} KPFormatDefaultRowV1;
static struct { atomic_flag lock; KPFormatDefaultRowV1 rows[2]; }
    kp_format_default = { ATOMIC_FLAG_INIT, {{0}} };
static void kp_fd_lock(void) { while (atomic_flag_test_and_set_explicit(&kp_format_default.lock, memory_order_acquire)) {} }
static void kp_fd_unlock(void) { atomic_flag_clear_explicit(&kp_format_default.lock, memory_order_release); }
static int kp_fd_same(KPFormatDefaultOwnerV1 a, KPFormatDefaultOwnerV1 b) {
    return a.event==b.event && a.ledger==b.ledger && a.generation==b.generation &&
           a.constructor==b.constructor && a.work==b.work && a.parent==b.parent;
}
static uint32_t kp_fd_event(KPFormatDefaultOwnerV1 o, uint32_t a, uintptr_t p, size_t b) {
    return o.event(o.ledger,o.generation,o.constructor,o.work,o.parent,a,p,b);
}
static KPFormatDefaultRowV1 kp_fd_snapshot(uintptr_t parent) {
    KPFormatDefaultRowV1 r={0}; kp_fd_lock();
    for (int i=0;i<2;i++) if (kp_format_default.rows[i].owner.event && kp_format_default.rows[i].owner.parent==parent) {r=kp_format_default.rows[i];break;}
    kp_fd_unlock();return r;
}
static int kp_fd_begin(const KPFormatDefaultOwnerV1 *input) {
    int at=-1;
    kp_fd_lock();
    for (int i=0;i<2;i++) {
        if (kp_format_default.rows[i].owner.event && kp_fd_same(kp_format_default.rows[i].owner,*input)) {kp_fd_unlock();return AVERROR(EINVAL);}
        if (!kp_format_default.rows[i].owner.event) at=i;
    }
    if (at>=0) kp_format_default.rows[at]=(KPFormatDefaultRowV1){*input,0,0,0};
    kp_fd_unlock();
    if (at<0) {kp_fd_event(*input,10,0,0);return AVERROR(ENOMEM);}
    if (kp_fd_event(*input,1,0,0)) {
        kp_fd_lock();if (kp_fd_same(kp_format_default.rows[at].owner,*input)) kp_format_default.rows[at]=(KPFormatDefaultRowV1){0};kp_fd_unlock();
        return AVERROR(EINVAL);
    }
    return 0;
}
static void kp_fd_abort(KPFormatDefaultOwnerV1 original) {
    int found=0;kp_fd_lock();
    for(int i=0;i<2;i++) if(kp_format_default.rows[i].owner.event && kp_fd_same(kp_format_default.rows[i].owner,original)) {
        kp_format_default.rows[i]=(KPFormatDefaultRowV1){0};found=1;break;
    }
    kp_fd_unlock();if(found) kp_fd_event(original,9,0,0);
}
static int kp_fd_attach(KPFormatDefaultOwnerV1 original, AVFormatContext *s) {
    KPFormatDefaultOwnerV1 attached=original;attached.parent=(uintptr_t)s;
    if(kp_fd_event(attached,2,0,sizeof(FormatContextInternal))) return AVERROR(EINVAL);
    int found=0;kp_fd_lock();
    for(int i=0;i<2;i++) if(kp_format_default.rows[i].owner.event && kp_fd_same(kp_format_default.rows[i].owner,original)) {kp_format_default.rows[i].owner=attached;found=1;break;}
    kp_fd_unlock();return found?0:AVERROR(EINVAL);
}
static int kp_fd_child(KPFormatDefaultRowV1 original, uintptr_t child, uint32_t key, uint32_t committed) {
    int found=0;kp_fd_lock();
    for(int i=0;i<2;i++) if(kp_format_default.rows[i].owner.event && kp_fd_same(kp_format_default.rows[i].owner,original.owner) && kp_format_default.rows[i].child==original.child && kp_format_default.rows[i].key==original.key && kp_format_default.rows[i].committed==original.committed) {
        kp_format_default.rows[i].child=child;kp_format_default.rows[i].key=key;kp_format_default.rows[i].committed=committed;found=1;break;
    }
    kp_fd_unlock();return found;
}
static int kp_fd_alloc(AVFormatContext *s) {
    static const char value[]=", ";
    KPFormatDefaultRowV1 r=kp_fd_snapshot((uintptr_t)s);
    uint32_t key;
    if(!r.owner.event || s->dump_separator) return AVERROR(EINVAL);
    key=kp_fd_event(r.owner,3,0,sizeof(value));
    if(key!=256) return AVERROR(EINVAL);
    s->dump_separator=av_malloc(sizeof(value));
    if(!s->dump_separator) {
        if(kp_fd_event(r.owner,5,0,sizeof(value))) return AVERROR(EINVAL);
        return 0; /* Original void defaults ignore genuine optional setter OOM. */
    }
    memcpy(s->dump_separator,value,sizeof(value));
    if(!kp_fd_child(r,(uintptr_t)s->dump_separator,key,0)) return AVERROR(EINVAL);
    r=kp_fd_snapshot((uintptr_t)s);
    if(kp_fd_event(r.owner,key|4,r.child,sizeof(value))) return AVERROR(EINVAL);
    return kp_fd_child(r,r.child,key,1)?0:AVERROR(EINVAL);
}
void ff_kp_format_default_free_v1(void *parent) {
    AVFormatContext *s=parent;KPFormatDefaultRowV1 r=kp_fd_snapshot((uintptr_t)parent);
    if(!r.owner.event || !r.child) return;
    if((uintptr_t)s->dump_separator!=r.child) {
        /* Contain the unattributed field before generic av_opt_free can free it.
         * Keep the exact original child/charge live and poison original reuse. */
        s->dump_separator=NULL;
        kp_fd_event(r.owner,11,r.child,3);return;
    }
    if(kp_fd_event(r.owner,r.key|6,r.child,3)) {
        /* Do not let generic AVOption cleanup bypass refused original authority. */
        s->dump_separator=NULL;return;
    }
    av_freep(&s->dump_separator);
    if(!kp_fd_child(r,0,0,0)) return;
    kp_fd_event(r.owner,r.key|(r.committed?7:8),r.child,3);
}
KPFormatDefaultOwnerV1 ff_kp_format_default_detach_v1(uintptr_t parent) {
    KPFormatDefaultOwnerV1 original={0};kp_fd_lock();
    for(int i=0;i<2;i++) if(kp_format_default.rows[i].owner.event && kp_format_default.rows[i].owner.parent==parent) {
        original=kp_format_default.rows[i].owner;kp_format_default.rows[i]=(KPFormatDefaultRowV1){0};break;
    }
    kp_fd_unlock();return original;
}
void ff_kp_format_default_parent_freed_v1(KPFormatDefaultOwnerV1 original) {
    if(original.event) kp_fd_event(original,9,0,0);
}
int kp_format_default_sizes_v1(uint32_t out[16]) {
    if(!out || out[0]!=64 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=3;out[3]=sizeof(KPFormatDefaultOwnerV1);out[4]=sizeof(KPFormatDefaultRowV1);
    out[5]=sizeof(kp_format_default);out[6]=2;out[7]=sizeof(FormatContextInternal);
    for(int i=8;i<16;i++) out[i]=0;return 0;
}
