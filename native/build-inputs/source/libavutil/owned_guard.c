/* GPL-3.0-only. Included in avutil; exactly three physical batch cells. */
#include "owned_guard.h"
typedef struct KGCell {uint64_t owner,dictionary;uintptr_t roots[4];} KGCell;
static SRWLOCK kg_gate=SRWLOCK_INIT;static KGCell kg_cells[3];
_Static_assert(sizeof(kg_cells)+sizeof(kg_gate)==152,"bounded physical guard cells");
static const size_t kg_bytes[4]={2,16,16,16};
static int kg_overlap(uintptr_t a,size_t an,uintptr_t b,size_t bn){
 if(!a||!b)return 0;if(an>UINTPTR_MAX-a||bn>UINTPTR_MAX-b)return 1;return a<b+bn&&b<a+an;
}
int kp_owned_guard_v1(uintptr_t p,size_t n){
 uint32_t i,j;int found=0;if(!p)return 0;if(n>UINTPTR_MAX-p)return 1;
 AcquireSRWLockShared(&kg_gate);
 for(i=0;i<3&&!found;i++)for(j=0;j<4;j++)if(kg_overlap(p,n,kg_cells[i].roots[j],kg_bytes[j])){found=1;break;}
 ReleaseSRWLockShared(&kg_gate);return found;
}
static int kg_reserve(uint64_t owner,uint64_t dictionary){
 uint32_t i;int slot=-1;if(!owner||!dictionary)return 0;AcquireSRWLockExclusive(&kg_gate);
 for(i=0;i<3;i++){if(kg_cells[i].owner==owner&&kg_cells[i].dictionary==dictionary){ReleaseSRWLockExclusive(&kg_gate);return 0;}if(!kg_cells[i].owner&&slot<0)slot=i;}
 if(slot>=0){kg_cells[slot].owner=owner;kg_cells[slot].dictionary=dictionary;}ReleaseSRWLockExclusive(&kg_gate);return slot>=0;
}
static void kg_release_empty(uint64_t owner,uint64_t dictionary){
 uint32_t i;AcquireSRWLockExclusive(&kg_gate);for(i=0;i<3;i++)if(kg_cells[i].owner==owner&&kg_cells[i].dictionary==dictionary){
  if(!kg_cells[i].roots[0]&&!kg_cells[i].roots[1]&&!kg_cells[i].roots[2]&&!kg_cells[i].roots[3])memset(kg_cells+i,0,sizeof(KGCell));break;}
 ReleaseSRWLockExclusive(&kg_gate);
}
static int kg_observe(uint64_t owner,uint64_t dictionary,uint32_t root,uintptr_t pointer){
 uint32_t i,j;int slot=-1,ok=0;if(root>=4||!pointer)return 0;AcquireSRWLockExclusive(&kg_gate);
 for(i=0;i<3;i++){if(kg_cells[i].owner==owner&&kg_cells[i].dictionary==dictionary)slot=i;
  for(j=0;j<4;j++)if(kg_overlap(pointer,kg_bytes[root],kg_cells[i].roots[j],kg_bytes[j]))goto done;}
 if(slot>=0&&!kg_cells[slot].roots[root]){kg_cells[slot].roots[root]=pointer;ok=1;}
done:ReleaseSRWLockExclusive(&kg_gate);return ok;
}
static int kg_free(uint64_t owner,uint64_t dictionary,uint32_t root,uintptr_t pointer){
 uint32_t i;int ok=0;if(root>=4||!pointer)return 0;AcquireSRWLockExclusive(&kg_gate);
 for(i=0;i<3;i++)if(kg_cells[i].owner==owner&&kg_cells[i].dictionary==dictionary&&kg_cells[i].roots[root]==pointer){
  /* No host callback under this gate. Remove only after actual original free. */
  av_free((void *)pointer);kg_cells[i].roots[root]=0;ok=1;break;}
 ReleaseSRWLockExclusive(&kg_gate);if(ok)kg_release_empty(owner,dictionary);return ok;
}
__declspec(dllexport) uint32_t kpx_util_guard_stats_v1(uint64_t *out,uint32_t n){
 uint32_t i,j;uint64_t cells=0,roots=0;if(!out||n!=6)return PP_POISONED;AcquireSRWLockShared(&kg_gate);
 for(i=0;i<3;i++){cells+=kg_cells[i].owner!=0;for(j=0;j<4;j++)roots+=kg_cells[i].roots[j]!=0;}
 ReleaseSRWLockShared(&kg_gate);out[0]=1;out[1]=6;out[2]=152;out[3]=3;out[4]=cells;out[5]=roots;return PP_OK;
}
