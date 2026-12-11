// GPL-3.0-only. Independent Windows Media Foundation AAC reference decoder.
// Diagnostic generated inputs only; no output endpoint or production use.
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>
#include <cmath>
#include <filesystem>
#include <fstream>
#include <iostream>
using Microsoft::WRL::ComPtr;
static void check(HRESULT hr) {
    if (FAILED(hr)) throw hr;
}
int wmain(int argc, wchar_t** argv) {
    if (argc != 3) return 2;
    HRESULT result = S_OK;
    bool com = false, mf = false;
    try {
        check(CoInitializeEx(nullptr, COINIT_MULTITHREADED)); com = true;
        check(MFStartup(MF_VERSION)); mf = true;
        {
            ComPtr<IMFSourceReader> reader;
            check(MFCreateSourceReaderFromURL(argv[1], nullptr, &reader));
            constexpr DWORD audio = static_cast<DWORD>(MF_SOURCE_READER_FIRST_AUDIO_STREAM);
            check(reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_ALL_STREAMS), FALSE));
            check(reader->SetStreamSelection(audio, TRUE));
            ComPtr<IMFMediaType> native, output;
            check(reader->GetNativeMediaType(audio, 0, &native));
            UINT32 rate = 0, channels = 0;
            check(native->GetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, &rate));
            check(native->GetUINT32(MF_MT_AUDIO_NUM_CHANNELS, &channels));
            if (rate == 0 || channels == 0 || channels > 8) throw E_INVALIDARG;
            check(MFCreateMediaType(&output));
            check(output->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Audio));
            check(output->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_Float));
            check(output->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, rate));
            check(output->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, channels));
            check(output->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 32));
            check(reader->SetCurrentMediaType(audio, nullptr, output.Get()));
            if (std::filesystem::exists(argv[2])) throw HRESULT_FROM_WIN32(ERROR_FILE_EXISTS);
            std::ofstream pcm(std::filesystem::path(argv[2]), std::ios::binary);
            if (!pcm) throw E_FAIL;
            unsigned long long frames = 0;
            bool ended = false;
            for (unsigned turn = 0; turn < 100000; ++turn) {
                DWORD stream = 0, flags = 0;
                LONGLONG timestamp = 0;
                ComPtr<IMFSample> sample;
                check(reader->ReadSample(audio, 0, &stream, &flags, &timestamp, &sample));
                if (flags & (MF_SOURCE_READERF_ERROR | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED)) throw E_FAIL;
                if (sample) {
                    ComPtr<IMFMediaBuffer> buffer;
                    check(sample->ConvertToContiguousBuffer(&buffer));
                    BYTE* data = nullptr;
                    DWORD length = 0;
                    check(buffer->Lock(&data, nullptr, &length));
                    if (length % (channels * sizeof(float)) != 0) { buffer->Unlock(); throw E_FAIL; }
                    const float* values = reinterpret_cast<const float*>(data);
                    bool finite = true;
                    for (DWORD i = 0; i < length / sizeof(float); ++i) finite &= std::isfinite(values[i]);
                    if (finite) pcm.write(reinterpret_cast<const char*>(data), length);
                    check(buffer->Unlock());
                    if (!finite || !pcm) throw E_FAIL;
                    frames += length / (channels * sizeof(float));
                }
                if (flags & MF_SOURCE_READERF_ENDOFSTREAM) { ended = true; break; }
            }
            if (!ended || frames == 0) throw E_FAIL;
            std::cout << "MF_REFERENCE rate=" << rate << " channels=" << channels << " frames=" << frames << " actual_eof=true\n";
        }
    } catch (HRESULT hr) {
        result = hr;
        std::cerr << "MF_REFERENCE_FAILED HRESULT=" << std::hex << static_cast<unsigned long>(hr) << "\n";
    }
    if (mf) MFShutdown();
    if (com) CoUninitialize();
    return FAILED(result) ? 1 : 0;
}
