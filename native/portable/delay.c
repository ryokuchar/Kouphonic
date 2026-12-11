/* GPL-3.0-only. Complete final-image function-import validation and SEH boundary.
   No FFmpeg call, media access, allocation, UI or global constructor occurs here. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#pragma warning(push)
/* The installed Microsoft header deliberately uses an anonymous union. */
#pragma warning(disable:4201)
#include <delayimp.h>
#pragma warning(pop)
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef struct KpDelayResult {
    uint32_t win32_error;
    uint32_t seh_error;
    uint32_t descriptors;
    uint32_t imports;
    char library[64];
    char symbol[128];
} KpDelayResult;

static int span(DWORD size, DWORD rva, size_t bytes) {
    return rva <= size && bytes <= (size_t)(size - rva);
}
static int native_name(const char *name) {
    return strcmp(name, "avutil-60.dll") == 0 ||
           strcmp(name, "avcodec-62.dll") == 0 ||
           strcmp(name, "avformat-62.dll") == 0 ||
           strcmp(name, "swresample-6.dll") == 0;
}
static const char *image_string(BYTE *base, DWORD size, DWORD rva, size_t limit) {
    size_t length;
    if (!span(size, rva, 1)) return NULL;
    for (length = 0; length < limit && span(size, rva, length + 1); ++length)
        if (base[rva + length] == 0) return (const char *)(base + rva);
    return NULL;
}
static int failure(KpDelayResult *result, DWORD error) {
    result->win32_error = error;
    return 0;
}
static int delay_exception(DWORD code, KpDelayResult *result) {
    /* Only MSVC delay-helper parameter/module/procedure failures are contained.
       This is not a catch-all for access violations or arbitrary native faults. */
    if (code == 0xC06D0057UL || code == 0xC06D007EUL || code == 0xC06D007FUL) {
        result->seh_error = code;
        return EXCEPTION_EXECUTE_HANDLER;
    }
    return EXCEPTION_CONTINUE_SEARCH;
}

__declspec(dllexport) int kp_resolve_final_imports(KpDelayResult *result) {
    BYTE *base = (BYTE *)GetModuleHandleW(NULL);
    IMAGE_DOS_HEADER *dos;
    IMAGE_NT_HEADERS64 *nt;
    IMAGE_DATA_DIRECTORY directory;
    DWORD size, index, seen = 0;
    const char *names[4] = { "avutil-60.dll", "avcodec-62.dll", "avformat-62.dll", "swresample-6.dll" };
    memset(result, 0, sizeof(*result));
    if (base == NULL) return failure(result, GetLastError());
    dos = (IMAGE_DOS_HEADER *)base;
    if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew < 0 || dos->e_lfanew > 1048576)
        return failure(result, ERROR_BAD_EXE_FORMAT);
    nt = (IMAGE_NT_HEADERS64 *)(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE || nt->OptionalHeader.Magic != IMAGE_NT_OPTIONAL_HDR64_MAGIC ||
        nt->OptionalHeader.NumberOfRvaAndSizes <= IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT)
        return failure(result, ERROR_BAD_EXE_FORMAT);
    size = nt->OptionalHeader.SizeOfImage;
    /* Reject an accidentally eager FFmpeg descriptor before identity APIs run. */
    directory = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    for (index = 0; directory.VirtualAddress != 0 && index < directory.Size / sizeof(IMAGE_IMPORT_DESCRIPTOR); ++index) {
        DWORD rva = directory.VirtualAddress + index * (DWORD)sizeof(IMAGE_IMPORT_DESCRIPTOR);
        IMAGE_IMPORT_DESCRIPTOR *entry;
        const char *name;
        if (!span(size, rva, sizeof(*entry))) return failure(result, ERROR_BAD_EXE_FORMAT);
        entry = (IMAGE_IMPORT_DESCRIPTOR *)(base + rva);
        if (entry->Name == 0) break;
        name = image_string(base, size, entry->Name, 256);
        if (name == NULL) return failure(result, ERROR_BAD_EXE_FORMAT);
        if (native_name(name)) {
            strcpy_s(result->library, sizeof(result->library), name);
            return failure(result, ERROR_INVALID_FUNCTION);
        }
    }
    directory = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT];
    if (!span(size, directory.VirtualAddress, directory.Size) || directory.Size < sizeof(ImgDelayDescr))
        return failure(result, ERROR_BAD_EXE_FORMAT);
    for (index = 0; index < directory.Size / sizeof(ImgDelayDescr); ++index) {
        ImgDelayDescr *entry = (ImgDelayDescr *)(base + directory.VirtualAddress + index * sizeof(ImgDelayDescr));
        const char *name;
        HMODULE module;
        DWORD symbol_index, bit = 0, n;
        if (entry->rvaDLLName == 0) break;
        if (entry->grAttrs != dlattrRva) return failure(result, ERROR_BAD_EXE_FORMAT);
        name = image_string(base, size, entry->rvaDLLName, sizeof(result->library));
        if (name == NULL || !native_name(name)) return failure(result, ERROR_BAD_EXE_FORMAT);
        for (n = 0; n < 4; ++n) if (strcmp(name, names[n]) == 0) bit = 1UL << n;
        if ((seen & bit) != 0) return failure(result, ERROR_BAD_EXE_FORMAT);
        seen |= bit;
        strcpy_s(result->library, sizeof(result->library), name);
        module = GetModuleHandleA(name);
        if (module == NULL) return failure(result, ERROR_MOD_NOT_FOUND);
        for (symbol_index = 0; symbol_index < 2048; ++symbol_index) {
            ULONGLONG thunk;
            size_t rva = (size_t)entry->rvaINT + symbol_index * sizeof(IMAGE_THUNK_DATA64);
            if (rva > MAXDWORD || !span(size, (DWORD)rva, sizeof(IMAGE_THUNK_DATA64)))
                return failure(result, ERROR_BAD_EXE_FORMAT);
            thunk = ((IMAGE_THUNK_DATA64 *)(base + rva))->u1.AddressOfData;
            if (thunk == 0) break;
            if (IMAGE_SNAP_BY_ORDINAL64(thunk)) {
                WORD ordinal = (WORD)IMAGE_ORDINAL64(thunk);
                sprintf_s(result->symbol, sizeof(result->symbol), "ordinal %u", (unsigned)ordinal);
                if (GetProcAddress(module, (LPCSTR)(ULONG_PTR)ordinal) == NULL)
                    return failure(result, ERROR_PROC_NOT_FOUND);
            } else {
                const char *symbol;
                if (thunk > MAXDWORD - 2) return failure(result, ERROR_BAD_EXE_FORMAT);
                symbol = image_string(base, size, (DWORD)thunk + 2, sizeof(result->symbol));
                if (symbol == NULL) return failure(result, ERROR_BAD_EXE_FORMAT);
                strcpy_s(result->symbol, sizeof(result->symbol), symbol);
                if (GetProcAddress(module, symbol) == NULL) return failure(result, ERROR_PROC_NOT_FOUND);
            }
            ++result->imports;
        }
        if (symbol_index == 2048) return failure(result, ERROR_BAD_EXE_FORMAT);
        ++result->descriptors;
        /* The helper itself does not catch RaiseException. This native SEH boundary does. */
        __try {
            HRESULT status = __HrLoadAllImportsForDll(name);
            if (FAILED(status)) return failure(result, HRESULT_CODE(status));
        } __except (delay_exception(GetExceptionCode(), result)) {
            return 0;
        }
    }
    if (seen != 15 || result->descriptors != 4) return failure(result, ERROR_BAD_EXE_FORMAT);
    result->library[0] = 0;
    result->symbol[0] = 0;
    return 1;
}
