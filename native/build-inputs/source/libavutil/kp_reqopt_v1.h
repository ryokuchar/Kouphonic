/* GPL-3.0-only. Proposed private corridor ABI; declarations are not implementation. */
#ifndef KP_REQOPT_V1_H
#define KP_REQOPT_V1_H
#include <stdint.h>
#include <stddef.h>
enum { KP_RO_VERSION=1, KP_RO_DOMAIN=0x524f5031, KP_RO_KEY_IGNORE_EDITLIST=1,
 KP_RO_VALUE_ONE=1, KP_RO_PAGE_BYTES=4096, KP_RO_PAYLOAD_ROWS=12,
 KP_RO_ALL_ROWS=13, KP_RO_DICTS=3, KP_RO_CONTROL_RECORDS=13 };
enum { KP_RO_DICT_SIZE_WORDS=36,KP_RO_FORMAT_SIZE_WORDS=16,KP_RO_COMBINED_SIZE_WORDS=68 };
enum { KP_RO_CALLER=0, KP_RO_WORKING=1, KP_RO_RESIDUAL=2 };
/* OpenResult.entered is a stage bitset, not a boolean: core implies URL. */
enum { KP_RO_URL_ATTEMPTED=1, KP_RO_CORE_ENTERED=2 };
enum { KP_RO_REAL_NULL=1, KP_RO_NEVER_ENTERED=2 };
enum { KP_RO_CAUSE_NONE=0,KP_RO_CAUSE_NATIVE=1,KP_RO_CAUSE_QUOTA=2,
 KP_RO_CAUSE_AUTHORITY=3,KP_RO_CAUSE_UNSUPPORTED=4,KP_RO_CAUSE_CANCELED=5 };
enum { KP_RO_KIND_PAGE=1,KP_RO_KIND_VALUE=2,KP_RO_KIND_KEY=3,
 KP_RO_KIND_HEADER=4,KP_RO_KIND_ARRAY=5 };
enum { KP_RO_MSG_NONE=0,KP_RO_MSG_VERSION=1,KP_RO_MSG_UNSUPPORTED=2,
 KP_RO_MSG_OWNER=3,KP_RO_MSG_STATE=4,KP_RO_MSG_WORK=5,KP_RO_MSG_PAGE_GRANT=6,
 KP_RO_MSG_GROUP_GRANT=7,KP_RO_MSG_OBSERVE=8,KP_RO_MSG_COMMIT=9,
 KP_RO_MSG_NULL_ROLLBACK=10,KP_RO_MSG_FREE_CREDIT=11,KP_RO_MSG_GROUP_END=12,
 KP_RO_MSG_PAGE_END=13,KP_RO_MSG_REQUIRED_EFFECT=14,KP_RO_MSG_NATIVE=15,
 KP_RO_MSG_URL_BRIDGE=16,KP_RO_MSG_CALLBACK=17 };
enum { KP_RO_NO_ROOT=0, KP_RO_PENDING_EMPTY=1, KP_RO_PENDING_ALLOCATED=2,
 KP_RO_LIVE=3, KP_RO_DEAD_UNCREDITED=4, KP_RO_QUARANTINED=5,
 KP_RO_PENDING_DEBT=6 };
/* Terminal allocated debt/quarantine preserves whether its original charge
 * was pending or committed. Only those base states accept exactly one bit. */
enum { KP_RO_STATE_MASK=255, KP_RO_ORIGINAL_PENDING=256,
 KP_RO_ORIGINAL_COMMITTED=512 };
enum { KP_RO_PAGE_RESERVE=1,KP_RO_PAGE_OBSERVE=2,KP_RO_PAGE_COMMIT=3,
 KP_RO_GROUP_RESERVE=4,KP_RO_ROOT_RESERVE=5,KP_RO_ROOT_OBSERVE=6,
 KP_RO_ROOT_COMMIT=7,KP_RO_ENTRY_TRANSFER=8,KP_RO_ROLE_MOVE=9,
 KP_RO_ROOT_ROLLBACK_NULL=10,KP_RO_ROOT_FREE_ACK=11,KP_RO_GROUP_END=12,
 KP_RO_PAGE_ROLLBACK_NULL=13,KP_RO_PAGE_FREE_ACK=14,KP_RO_WORK_PREPAY=15,
 KP_RO_WORK_COMPLETE=16,KP_RO_CONSTRUCTOR_END=17,KP_RO_WORK_PROGRESS=18 };
enum { KP_RO_BLOCK_BEGIN=1,KP_RO_BLOCK_END=2 };
typedef struct KPRoCapV1 KPRoCapV1;
typedef struct KPRoEventV1 KPRoEventV1;
typedef struct KPRoOutcomeV1 KPRoOutcomeV1;
typedef uint32_t (*KPRoEventFnV1)(void *,const KPRoCapV1 *,const KPRoEventV1 *,KPRoOutcomeV1 *);
struct KPRoCapV1 {
 uint32_t size,version;
 void *ledger; KPRoEventFnV1 event;
 uint64_t source_generation,source_lease,owner_nonce,work_epoch,constructor_serial;
 uint32_t domain,work_kind,key_tag,value_tag,flags,reserved;
};
typedef struct KPRoRefV1 { uint64_t dictionary_serial; uint32_t slot,role; } KPRoRefV1;
struct KPRoEventV1 {
 uint32_t size,version,action,row,kind,slot,role,flags;
 uint64_t allocation_serial,dictionary_serial,entry_serial;
 uintptr_t pointer; uint64_t request,operations,byte_visits,sequence;
};
struct KPRoOutcomeV1 {
 uint32_t size,version,status,message;
 int32_t native_code; uint32_t primary_kind,retirement_status,reserved;
 uint64_t causal_serial,sequence;
};
/* In OpenResult, outcome.native_code preserves the actual C propagation result
 * when URL/core was attempted. primary_kind distinguishes genuine native cause
 * from owned causal propagation; Rust typed LIMIT/POISONED still have native0.
 * With entered0 there is no native result: use the authenticated URL unentered
 * return, never a fabricated negative errno or a successful URL return. */
typedef struct KPRoRootV1 {
 uint64_t allocation_serial,dictionary_serial,entry_serial;
 uintptr_t pointer; uint64_t request,constructor_serial;
 uint32_t state,kind,slot,role,temporary,physical_dead;
 uint64_t event_sequence,reserved;
} KPRoRootV1;
typedef struct KPRoDictV1 {
 uint64_t serial,entry_serial,constructor_serial;
 uintptr_t header; uint32_t slot,role,state,root_mask;
 uint64_t transfer_sequence,reserved;
} KPRoDictV1;
typedef struct KPRoEntryV1 {uint64_t serial,dictionary_serial;uint32_t state,slot;uint64_t sequence;} KPRoEntryV1;
typedef struct KPRoFaultV1 {uint32_t status,message;int32_t native_code;uint32_t kind;uint64_t cause,sequence,work_epoch,constructor_serial;} KPRoFaultV1;
typedef struct KPRoWorkV1 {
 uint64_t epoch,spent_ops,spent_bytes,actual_ops,actual_bytes;
 uint64_t prepaid_ops,prepaid_bytes,cleanup_steps;
 uint32_t state,constructors,literal_calls,native_depth;
} KPRoWorkV1;
/* One bounded native entry frame; internal helpers borrow this same meter. */
/* Exec is defined below, with complete outliving scratch and journal. */
typedef struct KPRoPageAnchorV1 {
 KPRoRootV1 root; uint64_t page_serial; uint32_t state,registry_attached;
} KPRoPageAnchorV1;
typedef struct KPRoHostAnchorV1 {
 KPRoCapV1 cap; KPRoWorkV1 work; KPRoPageAnchorV1 page;
 KPRoRootV1 roots[KP_RO_PAYLOAD_ROWS]; KPRoDictV1 dictionaries[KP_RO_DICTS];
 KPRoEntryV1 entries[KP_RO_DICTS]; KPRoFaultV1 faults[3];
 uint64_t next_allocation,next_dictionary,next_entry,next_constructor,event_sequence;
 uint64_t bytes,temporary_bytes; uint32_t D,E,Tn,R,Rc,state,transaction,reserved;
} KPRoHostAnchorV1;
typedef struct KPRoRegistryV1 {
 KPRoCapV1 cap; uintptr_t page;
 uintptr_t dictionaries[KP_RO_DICTS];uint64_t dictionary_serials[KP_RO_DICTS];
 uint32_t states[KP_RO_DICTS];uint32_t state;
} KPRoRegistryV1;
typedef struct KPRoPageCoreV1 {
 KPRoCapV1 cap; KPRoRootV1 roots[KP_RO_PAYLOAD_ROWS];
 KPRoDictV1 dictionaries[KP_RO_DICTS];KPRoEntryV1 entries[KP_RO_DICTS];
 KPRoFaultV1 faults[3]; uint64_t page_serial,event_sequence;
 uint32_t state,active_slot,phase,reserved;
} KPRoPageCoreV1;
typedef struct KPRoCleanupPlanV1 {uintptr_t pointers[4];uint64_t serials[4];uint32_t verified,dead;} KPRoCleanupPlanV1;
/* All callback storage is in one automatic external frame, never in Page. */
typedef struct KPRoPageProjectionV1 {
 uintptr_t pointer;uint64_t request,allocation_serial,page_serial,event_sequence;
 uint32_t state,registry_attached;
} KPRoPageProjectionV1;
typedef struct KPRoControlProjectionV1 {
 uint64_t event_sequence;uint32_t transaction,owner_state,constructors,literal_calls;
 uint64_t actual_ops,actual_bytes;uint32_t work_state,native_depth;uint64_t cleanup_remaining;
} KPRoControlProjectionV1;
typedef struct KPRoGroupStampV1 {
 KPRoRootV1 roots[4];KPRoDictV1 dictionary;KPRoEntryV1 entry;
 KPRoPageProjectionV1 page;KPRoControlProjectionV1 control;
} KPRoGroupStampV1;
typedef struct KPRoBoundaryStampV1 {
 KPRoPageAnchorV1 page;KPRoWorkV1 work;KPRoFaultV1 faults[3];
 uint64_t next_allocation,next_dictionary,next_entry,next_constructor,event_sequence;
 uint64_t bytes,temporary_bytes;uint32_t D,E,Tn,R,Rc,state,transaction,reserved;
 uint32_t root_states[12];uint8_t zero[88];
} KPRoBoundaryStampV1;
typedef union KPRoStampBodyV1 {
 KPRoGroupStampV1 group;KPRoBoundaryStampV1 page,work;uint8_t bytes[552];
} KPRoStampBodyV1;
typedef struct KPRoRelevantStampV1 {KPRoCapV1 cap;KPRoStampBodyV1 body;} KPRoRelevantStampV1;
typedef struct KPRoPageJournalV1 {
 KPRoCapV1 cap;KPRoPageAnchorV1 page;
 uintptr_t detached_headers[3];uint64_t dictionary_serials[3];
 uint32_t registry_state,phase,physical_dead,reserved;
} KPRoPageJournalV1;
typedef struct KPRoScratchV1 {
 KPRoRelevantStampV1 saved_stamp,current_stamp;KPRoEventV1 event;
 KPRoOutcomeV1 outcome;KPRoCleanupPlanV1 cleanup;
} KPRoScratchV1;
typedef struct KPRoExecV1 {
 KPRoCapV1 cap;uint64_t local_ops,local_bytes,ops_cap,bytes_cap;uint32_t block,state;
 KPRoScratchV1 scratch;KPRoPageJournalV1 page_journal;
} KPRoExecV1;
typedef struct KPRoPageStorageV1 {KPRoPageCoreV1 core;} KPRoPageStorageV1;
typedef union KPRoPageV1 {KPRoPageCoreV1 core;KPRoPageStorageV1 storage;uint8_t bytes[KP_RO_PAGE_BYTES];uint64_t align;} KPRoPageV1;
_Static_assert(sizeof(KPRoRelevantStampV1)==640,"exact relevant stamp");
_Static_assert(sizeof(KPRoPageJournalV1)==256,"outliving page journal");
_Static_assert(sizeof(KPRoExecV1)==1880,"external explicit frame payload");
_Static_assert(sizeof(KPRoPageStorageV1)==1608,"page has no callback scratch");
_Static_assert(sizeof(KPRoPageStorageV1)<=KP_RO_PAGE_BYTES,"bounded page packing");
_Static_assert(sizeof(KPRoPageV1)==KP_RO_PAGE_BYTES,"exact page request");
typedef struct KPRoOpenResultV1 {uint32_t size,version,entered,format_consumed;KPRoOutcomeV1 outcome;KPRoRefV1 returned;} KPRoOpenResultV1;
/* Each function requires exact size/version/reserved fields. Unsupported tags,
 * flags, opcodes, role/class combinations refuse before consumption/mutation.
 * No public AVDictionary layout or foreign string pointer crosses this ABI.
 * Operation exports require their synchronous authenticated private scopes. */
/* Implemented utility operations use explicit same-DLL import/export linkage. */
#if defined(KPX_UTIL_BUILD)
#define KP_RO_UTIL_OP __declspec(dllexport)
#else
#define KP_RO_UTIL_OP __declspec(dllimport)
#endif
KP_RO_UTIL_OP uint32_t kp_reqopt_bootstrap_v1(const KPRoCapV1 *,KPRoOutcomeV1 *);
KP_RO_UTIL_OP uint32_t kp_reqopt_set_literal_v1(const KPRoCapV1 *,uint32_t key_tag,uint32_t value_tag,uint32_t flags,KPRoRefV1 *,KPRoOutcomeV1 *);
KP_RO_UTIL_OP uint32_t kp_reqopt_copy_v1(const KPRoCapV1 *,KPRoRefV1 source,uint32_t destination_slot,uint32_t flags,KPRoRefV1 *,KPRoOutcomeV1 *);
KP_RO_UTIL_OP uint32_t kp_reqopt_apply_global_v1(const KPRoCapV1 *,void *format,KPRoRefV1 *,KPRoOutcomeV1 *);
KP_RO_UTIL_OP uint32_t kp_reqopt_move_residual_v1(const KPRoCapV1 *,KPRoRefV1 *,KPRoRefV1 *,KPRoOutcomeV1 *);
KP_RO_UTIL_OP uint32_t kp_reqopt_apply_mov_bool_v1(const KPRoCapV1 *,void *format,void *mov_private,KPRoRefV1 *,KPRoOutcomeV1 *);
KP_RO_UTIL_OP uint32_t kp_reqopt_free_v1(const KPRoCapV1 *,KPRoRefV1 *,KPRoOutcomeV1 *);
KP_RO_UTIL_OP uint32_t kp_reqopt_finish_v1(const KPRoCapV1 *,KPRoOutcomeV1 *);
/* The Format wrapper carries existing URL authority separately. options are
 * references, never a raw caller dictionary. No hidden generic fallback. */
#if defined(KPX_FORMAT_BUILD)
#define KP_RO_FORMAT_OP __declspec(dllexport)
#else
#define KP_RO_FORMAT_OP __declspec(dllimport)
#endif
KP_RO_FORMAT_OP uint32_t kp_reqopt_open_empty_url_v1(const KPRoCapV1 *,const void *url_owner,void **format,const void *demux,KPRoRefV1 *,KPRoOpenResultV1 *);
#if defined(KP_RO_FORMAT_QUERY_BUILD)
#define KP_RO_FORMAT_QUERY __declspec(dllexport)
#else
#define KP_RO_FORMAT_QUERY __declspec(dllimport)
#endif
#if defined(KP_RO_UTIL_QUERY_BUILD)
#define KP_RO_UTIL_QUERY __declspec(dllexport)
#else
#define KP_RO_UTIL_QUERY __declspec(dllimport)
#endif
KP_RO_FORMAT_QUERY uint32_t kp_reqopt_sizes_v1(uint64_t *out,uint32_t capacity);
/* avutil owns private dictionary/control layout; avformat owns its literal
 * option-table/class descriptor. The combined query is in avformat. */
KP_RO_UTIL_QUERY uint32_t kp_reqopt_dict_sizes_v1(uint64_t *out,uint32_t capacity);
KP_RO_FORMAT_QUERY uint32_t kp_reqopt_format_sizes_v1(uint64_t *out,uint32_t capacity);
#endif
