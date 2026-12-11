/* SPDX-License-Identifier: GPL-3.0-only
 * Actual pinned libopus constructor/decode/free through guarded avutil.
 * Component quota refusals only; no application/source/output authority. */
#include <stdio.h>
#include <stdint.h>
#include <math.h>
#include <wchar.h>
#include <windows.h>
#include <opus_multistream.h>
#include "kp_heap.h"
int kp_opus_avutil_allocator_v1(void);
void av_max_alloc(size_t size);
#define CHECK(x) do { if (!(x)) { fprintf(stderr,"Failed line %d: %s\n",__LINE__,#x); return 1; } } while (0)
static KPHeapStats stats(void) {
 KPHeapStats s={0};
 if(kp_heap_stats_v1(1,(unsigned)sizeof(s),&s)!=0) ExitProcess(2);
 return s;
}
int main(void) {
 wchar_t exe[32768],dll[32768];
 DWORD en=GetModuleFileNameW(NULL,exe,32768),dn=GetModuleFileNameW(GetModuleHandleW(L"avutil-60.dll"),dll,32768);
 CHECK(en&&en<32768&&dn&&dn<32768);
 wchar_t *end=wcsrchr(exe,L'\\');CHECK(end);end[1]=0;
 CHECK(wcsncmp(exe,dll,wcslen(exe))==0&&wcscmp(dll+wcslen(exe),L"avutil-60.dll")==0);
 CHECK(kp_opus_avutil_allocator_v1()==1);
 av_max_alloc(8u*1024u*1024u);
 int bytes=opus_multistream_decoder_get_size(1,1),error=0;
 const unsigned char mapping[2]={0,1},packet[3]={0xf8,0xff,0xfe};
 float pcm[1920]={0};
 CHECK(bytes>0);CHECK(stats().live_bytes==0&&stats().pending_bytes==0);
 CHECK(kp_heap_task_begin_v1(7001,(uint64_t)bytes-1)==0);
 OpusMSDecoder *decoder=opus_multistream_decoder_create(48000,2,1,1,mapping,&error);
 CHECK(!decoder&&error==OPUS_ALLOC_FAIL);
 CHECK(stats().live_bytes==0&&stats().pending_bytes==0&&stats().refusals==1);
 CHECK(kp_heap_task_end_v1(7001)==0);
 uint64_t token=0;
 CHECK(kp_heap_external_reserve_v1(1,9001,KP_SHARED_BUDGET-(uint64_t)bytes+1,&token)==0);
 decoder=opus_multistream_decoder_create(48000,2,1,1,mapping,&error);
 CHECK(!decoder&&error==OPUS_ALLOC_FAIL&&stats().refusals==2);
 CHECK(kp_heap_external_cancel_v1(token,9001)==0);
 CHECK(stats().live_bytes==0&&stats().pending_bytes==0);
 CHECK(kp_heap_task_begin_v1(7002,KP_C_BUDGET)==0);
 decoder=opus_multistream_decoder_create(1,2,1,1,mapping,&error);
 CHECK(!decoder&&error==OPUS_BAD_ARG);
 CHECK(stats().live_bytes==0&&stats().pending_bytes==0&&stats().commits==stats().credits);
 decoder=opus_multistream_decoder_create(48000,2,1,1,mapping,&error);
 CHECK(decoder&&error==OPUS_OK);
 KPHeapStats live=stats();CHECK(live.live_bytes==(uint64_t)bytes&&live.c_bytes==(uint64_t)bytes&&live.opus_bytes==0&&live.live_count==1);
 int frames=opus_multistream_decode_float(decoder,packet,(opus_int32)sizeof(packet),pcm,960,0);
 CHECK(frames==960);for(unsigned i=0;i<1920;i++)CHECK(isfinite(pcm[i]));
 CHECK(stats().commits==live.commits&&stats().live_bytes==live.live_bytes);
 opus_multistream_decoder_destroy(decoder);
 CHECK(kp_heap_task_end_v1(7002)==0);
 KPHeapStats done=stats();CHECK(done.live_bytes==0&&done.pending_bytes==0&&done.flags==0&&done.commits==done.credits);
 printf("{\"allocator_policy\":1,\"actual_state_bytes\":%d,\"decoded_frames\":%d,\"refusals\":%llu,\"commits\":%llu,\"credits\":%llu,\"single_C_charge_for_state\":true,\"late_init_failure_freed\":true,\"same_process_recovery\":true,\"underlying_OS_exhaustion\":false,\"whole_process_memory\":false}\n",bytes,frames,(unsigned long long)done.refusals,(unsigned long long)done.commits,(unsigned long long)done.credits);
 return 0;
}
