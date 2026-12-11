/* GPL-3.0-only. Native-only helpers; AVTXContext never crosses the callback ABI. */
#ifndef KPT_INTERNAL_H
#define KPT_INTERNAL_H
#include "kpt_protocol.h"
KPTEventV2 kpt_event(const KPTScopeV2*,uint32_t);
uint32_t kpt_emit(const KPTScopeV2*,KPTEventV2*,KPTReplyV2*);
KPTScopeV2 kpt_root_begin(const KPTSourceV2*,uint32_t,uint32_t,uint64_t,uintptr_t,KPTShapeV2);
int kpt_root_finish(KPTScopeV2*,int,int);
int kpt_healthy(const KPTScopeV2*);
KPTCall kpt_call_begin(KPTScopeV2*,int,KPTShapeV2);
int kpt_call_end(KPTScopeV2*,KPTCall*,int);
int kpt_candidate_begin(AVTXContext*,KPTCall*,uint32_t);
int kpt_candidate_end(KPTScopeV2*,int);
int kpt_after_init(AVTXContext*,int);
void kpt_reset_done(AVTXContext*);
void kpt_fault(const KPTScopeV2*,uint32_t);
int kpt_buffer_alloc(AVTXContext*,uint32_t,size_t,int);
int kpt_buffer_array(AVTXContext*,uint32_t,size_t,size_t,int);
void kpt_buffer_free(AVTXContext*,uint32_t);
void *kpt_array_alloc(KPTScopeV2*,KPTCall*,size_t);
void kpt_array_nodes(KPTScopeV2*,void*);
void kpt_array_free(KPTScopeV2*,void**);
void kpt_root_free(KPTScopeV2*,void**);
void *kpt_match_realloc(KPTScopeV2*,KPTCall*,void*,unsigned*,size_t,uint64_t*);
void kpt_match_free(KPTScopeV2*,KPTCall*,void*,uint64_t*);
void *kpt_conversion_alloc(KPTScopeV2*,KPTCall*,size_t,uint64_t*);
void kpt_conversion_free(KPTScopeV2*,KPTCall*,void*,uint64_t*);
uint64_t kpt_footer_serial(void*,size_t);
void kpt_observe_reset(int);
void kpt_observe_boundary(int);
int kpt_test_filter(AVTXContext*,int,int,uint64_t,const char*);
void kpt_observe_collision(void);
void kpt_observe_identity(int);
int kpt_test_mode(void);
#endif
