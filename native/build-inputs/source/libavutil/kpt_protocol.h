/* GPL-3.0-only. Isolated implemented private ABI2; host/SDK admission remains open. */
#ifndef KPT_PROPOSED_V2_H
#define KPT_PROPOSED_V2_H
#include <stdint.h>
#include <stddef.h>
typedef struct KPTEventV2 KPTEventV2;
typedef struct KPTReplyV2 KPTReplyV2;
typedef uint32_t (*KPTCallbackV2)(void*,const KPTEventV2*,KPTReplyV2*);
typedef uint32_t (*KPTCommonCallback)(void*,uint64_t,uint64_t,uintptr_t,uint32_t,uint32_t,uintptr_t,size_t);
typedef struct KPTCommonInputV2 {uint32_t size,version;KPTCommonCallback common;KPTCallbackV2 tx;void*ledger;uint64_t generation,nonce;} KPTCommonInputV2;
typedef struct KPTCommonPayloadV2 {KPTCommonCallback common;KPTCallbackV2 tx;void*ledger;uint64_t generation,nonce;} KPTCommonPayloadV2;
typedef struct KPTSourceV2 {
    uint32_t size,version;
    KPTCallbackV2 callback;
    void *ledger;
    uint64_t generation,nonce;
    uintptr_t parent;
} KPTSourceV2;
typedef struct KPTScopeV2 {
    uint32_t size,version;
    KPTCallbackV2 callback;
    void *ledger;
    uint64_t generation,nonce;
    uintptr_t parent;
    uint64_t tree,array,occupant,attempt;
    uint32_t index,role;
} KPTScopeV2;
typedef struct KPTDescriptorV2 {uint64_t logical,serial;} KPTDescriptorV2;
typedef struct KPTDescriptorTaggedV2 {uint64_t logical,serial;uint32_t semantics,flags;} KPTDescriptorTaggedV2;
typedef struct KPTResultV2 {int32_t native_return;uint32_t origin;uint64_t attempt,failure;} KPTResultV2;
typedef struct KPTShapeV2 {uint32_t type,len,inv,map_dir;uint64_t flags;uint32_t codelet,cpu_flags;} KPTShapeV2;
struct KPTEventV2 {
    uint32_t size,version,action,kind;
    uint64_t generation,nonce;
    uintptr_t parent;
    uint64_t tree,array,occupant,attempt,parent_attempt,serial,predecessor,created_occupant;
    uintptr_t pointer;
    uint64_t logical,physical,child_array,element_serial;
    uint32_t index,role,start_nb,origin;
    int32_t native_return;
    uint32_t flags;
    uint64_t failure;
    KPTShapeV2 shape;
};
struct KPTReplyV2 {
    uint32_t size,version,status,flags;
    uint64_t serial,occupant,attempt,parent_attempt,tree;
    KPTResultV2 result;
};
typedef struct KPTFooterV2 {
    uint32_t size,version,kind,index;
    KPTSourceV2 source;
    uint64_t tree,parent_array,created_occupant,creation_attempt,serial,logical,physical;
} KPTFooterV2;
typedef struct KPTTicketV2 {
    uint64_t tree,serial,parent_array,created_occupant,cleanup_occupant,creation_attempt,predecessor;
    uintptr_t pointer;
    size_t logical,physical;
    uint32_t index,kind,state,flags;
} KPTTicketV2;
typedef struct KPTNodeV2 {
    uint64_t tree,array,occupant,attempt;
    uint32_t index,mode;
} KPTNodeV2;
typedef struct KPTAttemptV2 {
    uint64_t id,parent,tree,array,occupant;
    uint32_t index,kind,start_nb,state;
    uint32_t request_state,codelet,child0_state,child_count;
    KPTResultV2 result;
} KPTAttemptV2;
typedef struct KPTRootV2 {
    uint64_t tree,element_serial,array,occupant,last_attempt;
    uintptr_t pointer,element_pointer;
    size_t charged;
    uint32_t allocations,pending,role,state;
} KPTRootV2;
typedef struct KPTRequestStateV2 {uint32_t type,len,inv,map_dir;uint64_t flags;uint64_t eligible[2];uint32_t max_children,reserved;} KPTRequestStateV2;
typedef struct KPTCodeletAuthorityV2 {uint64_t flags;int32_t type,min_len,max_len,cpu_flags;uint32_t max_children,family;} KPTCodeletAuthorityV2;
typedef struct KPTRoleV2 {uint32_t state,slots,kind,reserved;} KPTRoleV2;
typedef struct KPTTransitionV2 {uint32_t parent_state,codelet,child0,child1;} KPTTransitionV2;

#define KPT_VERSION 2u
#define KPT_NONE 0xffffffffu
enum {KPT_ARRAY=1,KPT_MATCH=2,KPT_CONVERT=3,KPT_MAP=4,KPT_EXP=5,KPT_TMP=6};
enum {KPT_ROOT_BEGIN=1,KPT_ROOT_PUBLISH,KPT_ROOT_END,KPT_CALL_BEGIN,KPT_CALL_END,KPT_CAND_BEGIN,KPT_CAND_END,KPT_RESET,KPT_RESERVE,KPT_RETURNED,KPT_NULL,KPT_COMMIT,KPT_CONSUME,KPT_PREFREE,KPT_CREDIT,KPT_FAULT,KPT_CHECK,KPT_AFTER_INIT,KPT_QUERY,KPT_ROLLBACK,KPT_MATCH_QUERY};
enum {KPT_NATIVE=1,KPT_OWNER=2};
enum {KPT_TEST_NULL=1,KPT_TEST_REFUSE_CAND=2};
typedef struct KPTCall {uint64_t id,parent;int32_t start_nb,allowed;KPTShapeV2 shape;} KPTCall;
typedef struct KPTNativeStats {uint64_t calls,allocations,frees,reallocs,same,moved,physical,peak,live,reset_cleared,collision_prevented,boundary_seen,boundary_ok,identity_after_retry,forced_moves;} KPTNativeStats;
void kpt_sizes(uint32_t*,uint32_t);
int kpt_tx_init_owned(const KPTSourceV2*,uint32_t,uint32_t,uint64_t,uintptr_t,void**,void**,int,int,int,const void*,uint64_t,int);
void kpt_tx_uninit(void**);
void kpt_test_reset_stats(void);
void kpt_test_stats(KPTNativeStats*);
void kpt_test_choice(int);
int kpt_test_work(const KPTSourceV2*,uint32_t,unsigned);
#endif
