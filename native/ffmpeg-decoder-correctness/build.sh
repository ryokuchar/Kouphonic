#!/usr/bin/env bash
set -eu
root=$(pwd)
export PATH="$root/dev/research/tool-cache/msys-local/usr/bin:/usr/bin:$PATH"
base="$root/dev/research/tool-cache/ffmpeg-8.0.3-decoder-correctness"
cd "$base-build"
"$base-source/ffmpeg-8.0.3/configure" --toolchain=msvc --arch=x86_64 --target-os=win32 --prefix="$base-sdk" \
 --extra-cflags="-DKOUPHONIC_FLAC_GUARDFIX=1 -DKOUPHONIC_FLAC_FIFO_LIMIT=16777216 -DKOUPHONIC_FLAC_NUMBER36=1" --enable-shared --disable-static --disable-autodetect --disable-programs --disable-doc --disable-debug --disable-everything \
 --disable-avdevice --disable-avfilter --disable-swscale --enable-avformat --enable-avcodec --enable-avutil --enable-swresample \
 --enable-protocol=file --enable-demuxer=flac,wav --enable-parser=flac --enable-decoder=flac,pcm_u8,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le
make -j2
make install
