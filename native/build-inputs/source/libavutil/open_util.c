/* GPL-3.0-only. Native ticket lease bound to actual original caller frame. */
static int ko_open_ticket(KPXOwner *o,const KOOpenTicket *t){
 return t->size==136&&t->version==1&&!t->reserved&&t->owner_serial==o->owner_serial&&t->serial==o->open_serial&&
 t->parent==o->open_parent&&t->thread==o->owner_thread&&t->thread==GetCurrentThreadId()&&cap_equal(&t->cap,&o->cap);
}
uint32_t kpx_util_open_authorize_v1(void *raw,const PPSnapshot *s,uintptr_t parent,KOStep callback,KOOpenTicket *out){
 KPXOwner *o=raw;PPRequest q;PPSnapshot reply;uint32_t code;
 if(!o||!s||!parent||!callback||!out)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)||o->owner_thread!=GetCurrentThreadId()||o->open_state||o->state!=KPX_IDLE||o->local_fault||o->page.quarantined||
  s->borrow_active||s->block!=2||s->phase!=PP_LIVE||!snap_equal(s,&o->page.current)||o->open_next==UINT64_MAX){unlock(o);return PP_POISONED;}
 memset(&q,0,sizeof(q));memset(&reply,0,sizeof(reply));q.size=160;q.version=1;q.action=6;q.block=s->block;q.revision=s->revision;q.borrow_serial=s->borrow_serial;q.expected_page=s->page;q.debit_ops=parent;q.debit_bytes=(uintptr_t)callback;
 o->state=KPX_ADVANCING;o->thread_id=GetCurrentThreadId();unlock(o);
 code=o->page.bridge.snapshot(o->page.bridge.context,&s->cap,&q,&reply);
 AcquireSRWLockExclusive(&o->gate);
 if(code||!snap_equal(s,&reply)){o->page.quarantined=1;o->local_fault=PP_POISONED;if(!code)code=PP_POISONED;}
 else{o->open_serial=++o->open_next;o->open_parent=parent;o->open_callback=callback;o->open_context=s->cap.ledger;o->open_state=1;
  memset(out,0,sizeof(*out));out->size=136;out->version=1;out->owner_serial=o->owner_serial;out->serial=o->open_serial;out->parent=parent;out->thread=o->owner_thread;out->cap=s->cap;}
 o->state=KPX_IDLE;o->thread_id=0;unlock(o);return code;
}
uint32_t kpx_util_open_enter_v1(void *raw,KOOpenTicket *t,uintptr_t frame){
 KPXOwner *o=raw;if(!o||!t||!frame||frame%8)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(o->state!=KPX_IDLE||o->open_state!=1||!ko_open_ticket(o,t)||t->frame||overlap(frame,136,(uintptr_t)o,sizeof(*o))){unlock(o);return PP_POISONED;}
 o->open_frame=frame;o->open_state=2;o->open_stage=0;t->frame=frame;unlock(o);return PP_OK;
}
uint32_t kpx_util_open_stage_v1(void *raw,const KOOpenTicket *t,uint32_t stage,uintptr_t parent,uintptr_t priv,KOStepReply *out){
 KPXOwner *o=raw;uint32_t code;
 if(!o||!t||!out||stage>5)return PP_POISONED;
 if(stage>=4)AcquireSRWLockExclusive(&o->gate);else if(!try_lock(o))return PP_BUSY;
 if(o->state!=KPX_IDLE||o->open_state!=2||o->step_active||!ko_open_ticket(o,t)||t->frame!=o->open_frame||parent!=o->open_parent||
  (stage!=5&&stage!=o->open_stage)||(stage==5&&o->open_stage>5)){unlock(o);return PP_POISONED;}
 o->open_stage=stage;o->step_active=1;unlock(o);memset(out,0,sizeof(*out));
 code=o->open_callback(o->open_context,&t->cap,stage,parent,priv,t->frame,out);
 AcquireSRWLockExclusive(&o->gate);o->step_active=0;o->open_stage=stage+1;unlock(o);
 if(out->size!=24||out->version!=1||out->status!=code||out->native_code>0||out->flags>1||out->reserved)return PP_POISONED;
 return code;
}
uint32_t kpx_util_open_end_v1(void *raw,const KOOpenTicket *t){
 KPXOwner *o=raw;if(!o||!t)return PP_POISONED;AcquireSRWLockExclusive(&o->gate);
 if(!ko_open_ticket(o,t)||o->open_state!=2||o->step_active||o->open_frame!=t->frame||o->state!=KPX_IDLE){unlock(o);return PP_POISONED;}
 o->open_frame=0;o->open_state=3;unlock(o);return PP_OK;
}
uint32_t kpx_util_open_cancel_v1(void *raw,const KOOpenTicket *t){
 KPXOwner *o=raw;if(!o||!t)return PP_POISONED;AcquireSRWLockExclusive(&o->gate);
 if(!ko_open_ticket(o,t)||t->frame||o->step_active||o->state!=KPX_IDLE){unlock(o);return PP_POISONED;}
 if(o->open_state==1){o->open_state=3;}else if(o->open_state!=3){unlock(o);return PP_POISONED;}
 unlock(o);return PP_OK;
}
uint32_t kpx_util_open_stats_v1(void *raw,const KPRoCapV1 *cap,uint32_t stage,uintptr_t frame,uint64_t *out,uint32_t n){
 KPXOwner *o=raw;if(!o||!cap||!out||n!=8)return PP_POISONED;if(!try_lock(o))return PP_BUSY;
 if(!known(o)||o->open_state!=2||!o->step_active||o->owner_thread!=GetCurrentThreadId()||stage!=o->open_stage||frame!=o->open_frame||!cap_equal(cap,&o->cap)){unlock(o);return PP_POISONED;}
 out[0]=o->owner_serial;out[1]=o->open_serial;out[2]=o->open_parent;out[3]=o->open_frame;out[4]=o->open_stage;out[5]=o->open_state;out[6]=o->step_active;out[7]=o->owner_thread;unlock(o);return PP_OK;
}
