/* GPL-3.0-only. DATA import bridge and matched public AVFrame request-size witness.
 * libavutil/sha.h in the exact pinned 8.0.3 headers declares:
 *     extern const int av_sha_size;
 * ffmpeg-sys-next 8.0.1 emits a direct Rust data reference without dllimport;
 * MSVC's corrected DATA import library supplies __imp_av_sha_size. Explicit
 * dllimport makes that distinction visible and avoids treating DATA as code.
 * Never use this diagnostic value to copy/layout an opaque AVSHA structure.
 */
#include <stdint.h>
/* Upstream headers have intentional narrowing helpers and anonymous unions.
 * Scope this exclusion to that unchanged third-party header; authored C stays /WX. */
#pragma warning(push)
#pragma warning(disable: 4244 4201)
#include <libavutil/frame.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avio_internal.h>
#include <libavformat/avformat_internal.h>
#pragma warning(pop)
/* Matched public header witness; the unchanged av_frame_alloc requests exactly this. */
uint32_t kp_frame_root_size(void) { return (uint32_t)sizeof(AVFrame); }
__declspec(dllimport) extern const int av_sha_size;
uint32_t kp_ffmpeg_data_probe(void) { return (uint32_t)av_sha_size; }

/* Read the matched library's own opaque MD5 allocation size; never copy its layout. */
__declspec(dllimport) extern const int av_md5_size;
uint32_t kp_md5_root_size(void) { return (uint32_t)av_md5_size; }

/* Exact original upstream header, not a copied private layout. No private fields
 * cross the ABI or are accessed. aviobuf.c requests sizeof(FFIOContext) once. */
typedef char kp_ffio_size_must_be_296[(sizeof(FFIOContext) == 296) ? 1 : -1];
uint32_t kp_avio_root_size(void) { return (uint32_t)sizeof(FFIOContext); }

/* One matched avformat_alloc_context containing allocation. Native packets,
 * options and all other pointed-to children remain separate allocation rows. */
typedef char kp_format_size_must_be_632[(sizeof(FormatContextInternal) == 632) ? 1 : -1];
uint32_t kp_format_root_size(void) { return (uint32_t)sizeof(FormatContextInternal); }

unsigned kp_codec_root_size(void) { return (unsigned)sizeof(AVCodecContext); }
