/* GPL-3.0-only. Windows x64 C ABI v2; no Rust/FFmpeg types or allocator crossing.
 * Pointer validity/alignment is a caller precondition. Nonoverlapping outputs.
 * Sources/callback contexts stay pinned through serial close completion. All
 * calls are serial/nonreentrant except cancel; callbacks MUST contain panics.
 * No callback may retain buffers, open another source, or return pending IO.
 * Error text uses host storage, UTF-8, no terminator, at most 4096 bytes.
 */
#ifndef KOUPHONIC_FFMPEG_H
#define KOUPHONIC_FFMPEG_H
#include <stdint.h>
#include <stddef.h>
#define KP_ABI_VERSION 2u
#define KP_OK 0u
#define KP_EOF 1u
#define KP_UNSUPPORTED 2u
#define KP_INVALID 3u
#define KP_CAPACITY 4u
#define KP_CANCELED 5u
#define KP_IO 6u
#define KP_INTERNAL 7u
#define KP_BUSY 8u
#define KP_LIMIT 9u
#define KP_POISONED 10u
#define KP_I32 1u
#define KP_F32 2u
#define KP_F64 3u
#define KP_AUTO 0u
#define KP_WAV 1u
#define KP_MP4 2u
#define KP_ADTS 3u
#define KP_OGG 4u
#define KP_WAVPACK 5u
#define KP_FLAC 6u
#define KP_CODEC_ALAC 1u
#define KP_CODEC_AAC_LC 2u
#define KP_CODEC_OPUS 3u
#define KP_CODEC_WAVPACK 4u
#define KP_CODEC_PCM 5u
#define KP_CODEC_FLAC 6u
#define KP_CAP_ALAC 1u
#define KP_CAP_AAC 2u
#define KP_CAP_OPUS 4u
#define KP_CAP_WAVPACK 8u
#define KP_CAP_FLAC 16u
#define KP_INTEGRITY_NOT_APPLICABLE 0u
#define KP_INTEGRITY_ABSENT 1u
#define KP_INTEGRITY_INCOMPLETE 2u
#define KP_INTEGRITY_VERIFIED 3u
#define KP_INTEGRITY_MISMATCH 4u
#define KP_TOTAL_KNOWN 1u
#define KP_TOTAL_OBSERVED 2u
#define KP_TRIM_KNOWN 4u
#define KP_SEEK_ORIGIN_PREROLL 8u
#define KP_SEEK_INDEXED_PREROLL 16u
/* kp_pcm.reserved input: 0 native, KP_F32 or KP_F64 requested precision. */
typedef uint32_t (*kp_read_at)(void*,uint64_t,uint8_t*,uint32_t,uint32_t*,uint64_t*);
typedef struct {uint32_t size,flags;void *context;kp_read_at read_at;uint64_t length;} kp_source;
typedef struct {uint32_t size,sample_rate,channels,representation,valid_bits,reserved;uint64_t speaker_mask;} kp_spec;
typedef struct {uint32_t size,reserved;uint8_t *data;uint64_t capacity_bytes;uint32_t frames,representation;uint64_t start_frame;} kp_pcm;
typedef struct {uint32_t size,abi_version;uint64_t boundary_codecs,production_codecs;uint32_t avutil_version,avcodec_version,avformat_version,av_sha_size;} kp_capabilities;
typedef struct {uint32_t size,container,codec,profile,stream_index,stream_count,flags,default_audio_count;uint64_t total_frames;int64_t declared_duration;uint32_t timebase_num,timebase_den;int64_t raw_pts;uint64_t segment_revision;uint32_t integrity_status,reserved;} kp_stream_info;
typedef struct {uint32_t size,status;uint64_t source_cause;int32_t native_code;uint32_t required_text_bytes,integrity_status,reserved;} kp_error;
typedef struct {
 uint32_t size,version;
 uint32_t (*capabilities)(kp_capabilities*);
 uint32_t (*open)(const kp_source*,uint32_t,uint64_t*);
 uint32_t (*read)(uint64_t,kp_pcm*,kp_spec*);
 uint32_t (*seek)(uint64_t,uint64_t);
 uint32_t (*drain)(uint64_t,kp_pcm*,kp_spec*);
 uint32_t (*cancel)(uint64_t);
 uint32_t (*close)(uint64_t);
 uint32_t (*last_error)(uint64_t,kp_error*,uint8_t*,uint32_t);
 uint32_t (*stream_info)(uint64_t,kp_stream_info*,kp_spec*);
} kp_api;
typedef uint32_t (*kp_get_api)(uint32_t,uint32_t,kp_api*);
_Static_assert(sizeof(void*)==8,"Windows x64 only");
_Static_assert(sizeof(kp_source)==32,"source layout");
_Static_assert(sizeof(kp_spec)==32,"spec layout");
_Static_assert(sizeof(kp_pcm)==40,"pcm layout");
_Static_assert(sizeof(kp_capabilities)==40,"capabilities layout");
_Static_assert(sizeof(kp_error)==32,"error layout");
_Static_assert(sizeof(kp_stream_info)==80,"stream info layout");
_Static_assert(sizeof(kp_api)==80,"api layout");
/* Passive v1 extension; not part of kp_api and not a lifecycle credential.
 * Valid aligned nonoverlapping caller storage. Failure leaves output unchanged.
 * Requested component shapes only; no complete native/global/stack/OS bound. */
#define KP_RESOURCE_GEOMETRY_VERSION 1u
/* Aggregate five admitted Rust native requests only; C heaps, TLS/stack and
 * allocator overhead are excluded. Budget changes only narrow one future real
 * task's metadata grant while idle; they confer no playback/source authority. */
typedef struct kp_native_heap_v1 {
 uint32_t size,version;
 uint64_t limit_bytes,metadata_bytes,live_bytes,pending_bytes,peak_reserved_bytes;
 uint64_t allocations,frees,refusals,static_bytes,last_refused_source,active_task_source,task_opens,task_closes;
 uint32_t live_count,pending_count,row_limit,flags,fault_thread,last_task_thread;
} kp_native_heap_v1;
typedef uint32_t (*kp_get_native_heap_v1)(uint32_t,uint32_t,kp_native_heap_v1*);
typedef uint32_t (*kp_set_metadata_budget_v1)(uint32_t,uint64_t,uint32_t);
_Static_assert(sizeof(kp_native_heap_v1)==136,"native component heap v1");
/* Fixed singleton and per-calling-thread Rust payloads; accounting is partial
 * for every flags value. KP_RUNTIME_LIBOPUS_AVUTIL_HEAP identifies configured
 * libopus alloc/realloc/free routing through the guarded avutil heap only.
 * It grants no source ownership, codec admission or complete memory bound.
 * The current host requires this flag and refuses legacy zero/unknown bits.
 * This does not bound compiler/CRT/native TLS or stacks,
 * other native globals, dictionaries, allocator overhead or process memory.
 * Invalid calls leave caller storage unchanged. No source work is performed. */
#define KP_RUNTIME_LIBOPUS_AVUTIL_HEAP 1u
typedef struct kp_native_runtime_limits_v1 {
 uint32_t size,version;
 uint64_t adapter_static_bytes,lifecycle_static_bytes;
 uint64_t publication_tls_payload_bytes,lifecycle_tls_payload_bytes;
 uint64_t per_allocation_bytes,metadata_bytes;
 uint32_t metadata_items,metadata_depth,source_slots,flags;
 uint64_t typed_source_grant_bytes;
} kp_native_runtime_limits_v1;
typedef uint32_t (*kp_get_runtime_limits_v1)(uint32_t,uint32_t,kp_native_runtime_limits_v1*);
_Static_assert(sizeof(kp_native_runtime_limits_v1)==80,"runtime limits v1");
_Static_assert(offsetof(kp_native_runtime_limits_v1,typed_source_grant_bytes)==72,"runtime typed grant");
typedef struct kp_native_geometry_v1 {
 uint32_t size,version; uint64_t source_id;
 uint64_t adapter_static_bytes,typed_grant_bytes,io_request_bytes,scratch_request_bytes;
 uint64_t typed_live_bytes,typed_peak_bytes;
 uint32_t io_limit,scratch_limit,flags,reserved;
 uint64_t ledger_inline_bytes,source_family_inline_bytes,state_inline_bytes;
} kp_native_geometry_v1;
typedef uint32_t (*kp_get_resource_geometry_v1)(uint32_t,uint64_t,const kp_source*,uint32_t,kp_native_geometry_v1*);
_Static_assert(sizeof(kp_native_geometry_v1)==104,"resource geometry v1");
_Static_assert(offsetof(kp_native_geometry_v1,source_id)==8,"geometry source id");
_Static_assert(offsetof(kp_native_geometry_v1,ledger_inline_bytes)==80,"geometry contained layouts");
/* One-shot structural Opus ID-page preflight on the original open thread.
 * Cache remains source-owned; no decoder/PCM/startup/final-release admission.
 * Operational errors are sticky. Failure leaves caller output unchanged. */
#define KP_SOURCE_PREFLIGHT_VERSION 1u
#define KP_PREFLIGHT_HEADER_ONLY 1u
typedef struct kp_source_preflight_v1 {
 uint32_t size,version; uint64_t source_id; uint32_t container,flags;
 uint32_t channels,mapping_family; int32_t header_gain_q8; uint32_t pre_skip;
 uint64_t header_read_bytes,id_page_bytes; uint32_t header_requests,reserved;
 uint64_t scratch_request_bytes;
} kp_source_preflight_v1;
typedef uint32_t (*kp_get_source_preflight_v1)(uint32_t,uint64_t,const kp_source*,uint32_t,kp_source_preflight_v1*);
_Static_assert(sizeof(kp_source_preflight_v1)==72,"preflight v1");
_Static_assert(offsetof(kp_source_preflight_v1,header_read_bytes)==40,"preflight work");
_Static_assert(offsetof(kp_source_preflight_v1,scratch_request_bytes)==64,"preflight scratch");
/* Opaque lifecycle v1 (explicit source-lifecycle build or diagnostic build). No Rust object/layout crosses this ABI.
 * Trusted host retains contexts and consumes actual typed retirement proofs.
 * Actions: 0 open, 1 info, 2 read, 3 drain, 4 close, 5 closed, 6 seek.
 * Role0 inspection refuses read/drain/seek. Role1 seek accepts one anchor on a
 * fresh completed AAC source before PCM; further anchors require actual old
 * source retirement and a fresh original source, not a repeated C6 grant.
 * No ordinary, numerical or complete-resource admission follows. */
typedef struct kp_host_source_v1 {uint32_t size,version;void *context;uint32_t (*validate)(void*,const kp_source*,uint32_t);uint32_t kind,reserved;} kp_host_source_v1;
typedef struct kp_final_challenge_v1 {uint32_t size,version;uint64_t ticket,native_id;kp_source source;void *host_context;} kp_final_challenge_v1;
typedef struct kp_host_final_v1 {uint32_t size,version;void *context;uint32_t (*consume)(void*,const kp_final_challenge_v1*);} kp_host_final_v1;
typedef struct kp_lifecycle_state_v1 {uint32_t size,version;uint64_t generation;uint32_t rc,work;uint64_t ticket,layout[10],extra_static_bytes;} kp_lifecycle_state_v1;
typedef struct kp_lifecycle_v1 {uint32_t size,version;kp_api api;
 uint32_t (*open_source)(const kp_host_source_v1*,const kp_source*,uint32_t,uint64_t*);
 uint32_t (*closed)(uint64_t,const kp_source*,uint64_t*);
 uint32_t (*release)(uint64_t,const kp_host_final_v1*);
 uint32_t (*state)(kp_lifecycle_state_v1*);
} kp_lifecycle_v1;
typedef uint32_t (*kp_get_lifecycle_v1)(uint32_t,uint32_t,kp_lifecycle_v1*);
_Static_assert(sizeof(kp_host_source_v1)==32,"host source v1");
_Static_assert(sizeof(kp_final_challenge_v1)==64,"final challenge v1");
_Static_assert(sizeof(kp_host_final_v1)==24,"host final v1");
_Static_assert(sizeof(kp_lifecycle_state_v1)==120,"lifecycle state v1");
_Static_assert(sizeof(kp_lifecycle_v1)==120,"lifecycle table v1");

/* Requested av_malloc family, typed Rust owners and libopus outer state only.
 * Group totals include pending reservations; live_bytes excludes pending. */
typedef struct KpSharedHeapV1 {
 uint32_t size,version;
 uint64_t limit_bytes,live_bytes,pending_bytes,peak_reserved,c_bytes,rust_bytes,opus_bytes;
 uint64_t commits,credits,refusals,last_refused_bytes,last_refused_source,active_task,static_bytes;
 uint32_t live_count,pending_count,row_limit,flags,last_refused_group,reserved;
} KpSharedHeapV1;
uint32_t kp_ffmpeg_shared_heap_v1(uint32_t,uint32_t,KpSharedHeapV1*);
uint32_t kp_ffmpeg_c_budget_v1(uint32_t,uint64_t,uint32_t);

#endif
