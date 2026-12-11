/* SPDX-License-Identifier: GPL-3.0-only. Exact configured component reference.
 * Input carries the original OpusHead; output stays in its declared channel
 * order. Python separately converts Vorbis order to native speaker order. */
#define _CRT_SECURE_NO_WARNINGS
#include <stdio.h>
#include <stdint.h>
#include <math.h>
#include <string.h>
#include <opus_multistream.h>
#include "kp_heap.h"
extern unsigned kp_opus_avutil_allocator_v1(void);
#define CHECK(x) do { if (!(x)) { fprintf(stderr,"Failed line %d: %s\n",__LINE__,#x); return 1; } } while (0)
static unsigned char packet[65536],header[65025];
static float pcm[5760*8];
int main(int argc,char **argv) {
 CHECK(argc==3&&kp_opus_avutil_allocator_v1()==1);
 FILE *in=fopen(argv[1],"rb"),*out=fopen(argv[2],"wbx");CHECK(in&&out);
 uint32_t bytes;CHECK(fread(&bytes,4,1,in)==1&&bytes>=19&&bytes<=sizeof(header));
 CHECK(fread(header,bytes,1,in)==1&&memcmp(header,"OpusHead",8)==0);
 unsigned channels=header[9],streams=header[18]?header[19]:1,coupled=header[18]?header[20]:channels-1;
 CHECK(channels>=1&&channels<=8&&header[8]<16&&(header[18]==0||header[18]==1));
 CHECK(bytes>=(header[18]?21+channels:19));
 CHECK(header[8]!=1||bytes==(header[18]?21+channels:19));
 unsigned char mapping[8]={0,1};if(header[18])for(unsigned i=0;i<channels;i++)mapping[i]=header[21+i];
 int error=0;OpusMSDecoder *decoder=opus_multistream_decoder_create(48000,(int)channels,(int)streams,(int)coupled,mapping,&error);CHECK(decoder&&error==OPUS_OK);
 int gain=(int16_t)((unsigned)header[16]|(unsigned)header[17]<<8);
 CHECK(opus_multistream_decoder_ctl(decoder,OPUS_SET_GAIN(gain))==OPUS_OK);
 CHECK(opus_multistream_decoder_ctl(decoder,OPUS_SET_PHASE_INVERSION_DISABLED(0))==OPUS_OK);
 unsigned packets=0,total=0;
 while(fread(&bytes,4,1,in)==1) {
  CHECK(++packets<=1024&&bytes>0&&bytes<=sizeof(packet));CHECK(fread(packet,bytes,1,in)==1);
  int frames=opus_multistream_decode_float(decoder,packet,(opus_int32)bytes,pcm,5760,0);CHECK(frames>0&&frames<=5760);
  total+=(unsigned)frames;CHECK(total<=262144);
  for(unsigned i=0;i<(unsigned)frames*channels;i++)CHECK(isfinite(pcm[i]));
  CHECK(fwrite(pcm,sizeof(float),(size_t)frames*channels,out)==(size_t)frames*channels);
 }
 CHECK(feof(in)&&!ferror(in));opus_multistream_decoder_destroy(decoder);CHECK(fclose(in)==0&&fclose(out)==0);
 KPHeapStats heap={0};CHECK(kp_heap_stats_v1(1,sizeof(heap),&heap)==0);
 CHECK(!heap.live_bytes&&!heap.pending_bytes&&!heap.flags&&heap.commits==heap.credits);
 printf("{\"packets\":%u,\"raw_frames\":%u,\"channels\":%u,\"streams\":%u,\"coupled\":%u,\"gain_q8\":%d,\"heap_peak\":%llu,\"balanced_commits\":%llu,\"live_bytes\":0,\"pending_bytes\":0,\"independent_codec_oracle\":false}\n",packets,total,channels,streams,coupled,gain,(unsigned long long)heap.peak_reserved,(unsigned long long)heap.commits);return 0;
}
