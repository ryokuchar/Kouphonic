/* GPL-3.0-only. Synthetic non-FFmpeg private graph and initializer sentinels.
 * Uses only test-owned paths supplied through a child-process environment. */
#include <windows.h>
#include "../../native/optional-ffmpeg/abi/kouphonic_ffmpeg.h"
#if FIXTURE_KIND == 1
__declspec(dllexport) unsigned fixture_data=71;
__declspec(dllexport) unsigned fixture_leaf_value(void){return fixture_data;}
#define SENTINEL L"leaf.init"
#elif FIXTURE_KIND == 2
__declspec(dllimport) extern unsigned fixture_data;
__declspec(dllexport) unsigned fixture_node_value(void){return fixture_data+1;}
#define SENTINEL L"node.init"
#else
__declspec(dllimport) unsigned fixture_node_value(void);
__declspec(dllexport) uint32_t kp_ffmpeg_get_api(uint32_t version,uint32_t capacity,kp_api *out){
 wchar_t mode[32];DWORD n;
 (void)version;(void)capacity;
 if(fixture_node_value()!=72){return KP_INTERNAL;}
 ZeroMemory(out,sizeof(*out));out->version=KP_ABI_VERSION;out->size=1;
 n=GetEnvironmentVariableW(L"KOUPHONIC_P1A_BAD_TABLE",mode,32);
 if(n && lstrcmpW(mode,L"version")==0){out->size=sizeof(*out);out->version=999;}
 if(n && lstrcmpW(mode,L"functions")==0){out->size=sizeof(*out);}
 return KP_OK;
}
#define SENTINEL L"adapter.init"
#endif
BOOL WINAPI DllMain(HINSTANCE instance,DWORD reason,LPVOID reserved){
 (void)instance;(void)reserved;
 if(reason==DLL_PROCESS_ATTACH){
  wchar_t root[32768];DWORD n=GetEnvironmentVariableW(L"KOUPHONIC_P1A_SENTINEL_ROOT",root,32000);
  if(n>0 && n<32000){root[n++]=L'\\';lstrcpyW(root+n,SENTINEL);HANDLE file=CreateFileW(root,GENERIC_WRITE,FILE_SHARE_READ,NULL,CREATE_NEW,FILE_ATTRIBUTE_NORMAL,NULL);if(file!=INVALID_HANDLE_VALUE){CloseHandle(file);}}
#if FIXTURE_KIND == 2
  if(GetEnvironmentVariableW(L"KOUPHONIC_P1A_FAIL_NODE",root,32)>0){return FALSE;}
#endif
 }
 return TRUE;
}
