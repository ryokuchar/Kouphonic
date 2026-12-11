/* GPL-3.0-only. Included after original Format Packet helpers in options.c.
 * Two finite records; callbacks outside the lock, full-value revalidation.
 * Cleared native index is not a credit: Rust retains refused original debt. */
#include "kp_format_url.h"
typedef struct KPFormatUrlRowV1 {
    KPFormatUrlOwnerV1 owner;
    uintptr_t child;
    uint32_t key, committed;
} KPFormatUrlRowV1;
static struct { atomic_flag lock; KPFormatUrlRowV1 rows[2]; }
    kp_format_url = { ATOMIC_FLAG_INIT, {{0}} };
static void kp_fu_lock(void) { while (atomic_flag_test_and_set_explicit(&kp_format_url.lock, memory_order_acquire)) {} }
static void kp_fu_unlock(void) { atomic_flag_clear_explicit(&kp_format_url.lock, memory_order_release); }
static int kp_fu_same(KPFormatUrlOwnerV1 a, KPFormatUrlOwnerV1 b) {
    return a.event==b.event && a.ledger==b.ledger && a.generation==b.generation &&
           a.constructor==b.constructor && a.work==b.work && a.parent==b.parent;
}
static uint32_t kp_fu_event(KPFormatUrlOwnerV1 o, uint32_t a, uintptr_t p, size_t b) {
    return o.event(o.ledger,o.generation,o.constructor,o.work,o.parent,a,p,b);
}
static KPFormatUrlRowV1 kp_fu_snapshot(uintptr_t parent) {
    KPFormatUrlRowV1 r={0}; kp_fu_lock();
    for (int i=0;i<2;i++) if (kp_format_url.rows[i].owner.event && kp_format_url.rows[i].owner.parent==parent) {r=kp_format_url.rows[i];break;}
    kp_fu_unlock();return r;
}
int ff_kp_format_url_begin_v1(const KPFormatUrlOwnerV1 *input) {
    int at=-1;
    kp_fu_lock();
    for (int i=0;i<2;i++) {
        if (kp_format_url.rows[i].owner.event && (kp_fu_same(kp_format_url.rows[i].owner,*input) || kp_format_url.rows[i].owner.parent==input->parent)) {kp_fu_unlock();return AVERROR(EINVAL);}
        if (!kp_format_url.rows[i].owner.event) at=i;
    }
    if (at>=0) kp_format_url.rows[at]=(KPFormatUrlRowV1){*input,0,0,0};
    kp_fu_unlock();
    if (at<0) {kp_fu_event(*input,10,0,0);return AVERROR(ENOMEM);}
    if (kp_fu_event(*input,1,0,0)) {
        kp_fu_lock();if (kp_fu_same(kp_format_url.rows[at].owner,*input)) kp_format_url.rows[at]=(KPFormatUrlRowV1){0};kp_fu_unlock();
        return AVERROR(EINVAL);
    }
    return 0;
}
static int kp_fu_child(KPFormatUrlRowV1 original, uintptr_t child, uint32_t key, uint32_t committed) {
    int found=0;kp_fu_lock();
    for(int i=0;i<2;i++) if(kp_format_url.rows[i].owner.event && kp_fu_same(kp_format_url.rows[i].owner,original.owner) && kp_format_url.rows[i].child==original.child && kp_format_url.rows[i].key==original.key && kp_format_url.rows[i].committed==original.committed) {
        kp_format_url.rows[i].child=child;kp_format_url.rows[i].key=key;kp_format_url.rows[i].committed=committed;found=1;break;
    }
    kp_fu_unlock();return found;
}
int ff_kp_format_url_alloc_v1(void *parent,const char *filename) {
    AVFormatContext *s=parent; static const char value[]="";
    KPFormatUrlRowV1 r=kp_fu_snapshot((uintptr_t)s);
    uint32_t key;
    if(!r.owner.event) {s->url=av_strdup(filename?filename:"");return s->url?0:AVERROR(ENOMEM);}
    if(filename || s->url) return AVERROR(EINVAL);
    key=kp_fu_event(r.owner,3,0,sizeof(value));
    if(key!=256) return AVERROR(EINVAL);
    s->url=av_malloc(sizeof(value));
    if(!s->url) {
        /* Preserve the genuine allocation cause; acknowledgement failure remains
         * separately recorded by its original owner as pending retirement debt. */
        (void)kp_fu_event(r.owner,5,0,sizeof(value));
        return AVERROR(ENOMEM); /* Original empty URL failure is fatal. */
    }
    memcpy(s->url,value,sizeof(value));
    if(!kp_fu_child(r,(uintptr_t)s->url,key,0)) return AVERROR(EINVAL);
    r=kp_fu_snapshot((uintptr_t)s);
    if(kp_fu_event(r.owner,key|4,r.child,sizeof(value))) return AVERROR(EINVAL);
    return kp_fu_child(r,r.child,key,1)?0:AVERROR(EINVAL);
}
void ff_kp_format_url_free_v1(void *parent) {
    AVFormatContext *s=parent;KPFormatUrlRowV1 r=kp_fu_snapshot((uintptr_t)parent);
    if(!r.owner.event || !r.child) return;
    if((uintptr_t)s->url!=r.child) {
        /* Contain the unattributed field before generic av_opt_free can free it.
         * Keep the exact original child/charge live and poison original reuse. */
        s->url=NULL;
        kp_fu_event(r.owner,11,r.child,1);return;
    }
    if(kp_fu_event(r.owner,r.key|6,r.child,1)) {
        /* Do not let generic AVOption cleanup bypass refused original authority. */
        s->url=NULL;return;
    }
    av_freep(&s->url);
    if(!kp_fu_child(r,0,0,0)) return;
    kp_fu_event(r.owner,r.key|(r.committed?7:8),r.child,1);
}
KPFormatUrlOwnerV1 ff_kp_format_url_detach_v1(uintptr_t parent) {
    KPFormatUrlOwnerV1 original={0};kp_fu_lock();
    for(int i=0;i<2;i++) if(kp_format_url.rows[i].owner.event && kp_format_url.rows[i].owner.parent==parent) {
        original=kp_format_url.rows[i].owner;kp_format_url.rows[i]=(KPFormatUrlRowV1){0};break;
    }
    kp_fu_unlock();return original;
}
void ff_kp_format_url_parent_freed_v1(KPFormatUrlOwnerV1 original) {
    if(original.event) kp_fu_event(original,9,0,0);
}
int kp_format_url_sizes_v1(uint32_t out[16]) {
    if(!out || out[0]!=64 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=1;out[3]=sizeof(KPFormatUrlOwnerV1);out[4]=sizeof(KPFormatUrlRowV1);
    out[5]=sizeof(kp_format_url);out[6]=2;out[7]=sizeof(FormatContextInternal);
    for(int i=8;i<16;i++) out[i]=0;return 0;
}
