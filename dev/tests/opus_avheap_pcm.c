/* SPDX-License-Identifier: GPL-3.0-only. Component PCM capture with the exact
 * rebuilt archive. No application admission or independent oracle authority. */
#define _CRT_SECURE_NO_WARNINGS
#include <stdio.h>
#include <stdint.h>
#include <math.h>
#include <opus_multistream.h>
#define CHECK(x) do { if (!(x)) { fprintf(stderr,"Failed line %d: %s\n",__LINE__,#x); return 1; } } while (0)
int main(int argc,char **argv) {
 CHECK(argc==3);FILE *in=fopen(argv[1],"rb"),*out=fopen(argv[2],"wb");CHECK(in&&out);
 uint32_t header[3];CHECK(fread(header,sizeof(header),1,in)==1&&header[0]==0x4b504f50&&header[1]==2);
 int error=0;unsigned char mapping[2]={0,1},packet[8192];float pcm[11520];
 OpusMSDecoder *decoder=opus_multistream_decoder_create(48000,2,1,1,mapping,&error);CHECK(decoder&&error==OPUS_OK);
 CHECK(opus_multistream_decoder_ctl(decoder,OPUS_SET_GAIN((int32_t)header[2]))==OPUS_OK);
 CHECK(opus_multistream_decoder_ctl(decoder,OPUS_SET_PHASE_INVERSION_DISABLED(0))==OPUS_OK);
 unsigned packets=0,total=0;uint32_t bytes;
 while(fread(&bytes,sizeof(bytes),1,in)==1) {
  CHECK(++packets<=512&&bytes>0&&bytes<=sizeof(packet));CHECK(fread(packet,bytes,1,in)==1);
  int frames=opus_multistream_decode_float(decoder,packet,(opus_int32)bytes,pcm,5760,0);CHECK(frames>0);
  total+=(unsigned)frames;CHECK(total<=262144);
  for(unsigned i=0;i<(unsigned)frames*2;i++)CHECK(isfinite(pcm[i]));
  CHECK(fwrite(pcm,sizeof(float),(size_t)frames*2,out)==(size_t)frames*2);
 }
 CHECK(feof(in)&&!ferror(in));opus_multistream_decoder_destroy(decoder);CHECK(fclose(in)==0&&fclose(out)==0);
 printf("{\"packets\":%u,\"raw_frames\":%u,\"channels\":2,\"independent_codec_oracle\":false,\"application_admission\":false}\n",packets,total);return 0;
}
