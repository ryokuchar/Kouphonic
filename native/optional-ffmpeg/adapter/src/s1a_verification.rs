//! GPL-3.0-only. Opt-in component fixture hook; absent from ordinary DLLs.
//! Not part of ABI2, not an ABI3 receipt, and never native-total admission.
use crate::backing::Site;
use kouphonic_ffmpeg_abi::*;
use std::sync::atomic::{AtomicU64, Ordering::*};
static GENERATION: AtomicU64 = AtomicU64::new(0);
static ENTERED: AtomicU64 = AtomicU64::new(0);
static RELEASE: AtomicU64 = AtomicU64::new(0);
static FLAGS: AtomicU64 = AtomicU64::new(0);
static BEFORE: AtomicU64 = AtomicU64::new(0);
static AFTER: AtomicU64 = AtomicU64::new(0);
static ERROR: AtomicU64 = AtomicU64::new(0);
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetEvent(event: *mut std::ffi::c_void) -> i32;
    fn WaitForSingleObject(event: *mut std::ffi::c_void, milliseconds: u32) -> u32;
}
pub fn before_dealloc(generation: u64, site: Site) -> bool {
    if FLAGS.load(Acquire) & !2u64 != 0
        || !matches!(site, Site::Io)
        || GENERATION.load(Acquire) != generation
    {
        return true;
    }
    if BEFORE.compare_exchange(0, 1, AcqRel, Acquire).is_err() {
        return true;
    }
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return false;
    }
    true
}
pub fn after_dealloc(generation: u64, site: Site) -> bool {
    if FLAGS.load(Acquire) & !2u64 != 0
        || !matches!(site, Site::Io)
        || GENERATION.load(Acquire) != generation
    {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    // The real dealloc has returned. Inject a refused credit, retaining the
    // charged permit and exercising Slot's actual nonzero-cleanup failure.
    FLAGS.load(Acquire) & 2 != 0
}
/// Actual native destructor has returned. Original Frame permit is still charged.
pub fn after_frame_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 4 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_md5_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 8 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_avio_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 16 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_buffer_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 32 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_format_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 64 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_codec_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 128 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_opus_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 256 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_common_free(generation: u64) -> bool {
    if FLAGS.load(Acquire) & 512 == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
pub fn after_common_child_free(generation: u64, site:u32) -> bool {
    let bit=match site{2=>1024,3=>2048,4=>4096,5=>8192,_=>return false};
    if FLAGS.load(Acquire) & bit == 0 || GENERATION.load(Acquire) != generation {
        return false;
    }
    AFTER.fetch_add(1, AcqRel);
    BEFORE.fetch_add(1, AcqRel);
    if unsafe { SetEvent(ENTERED.load(Acquire) as usize as *mut _) } == 0
        || unsafe { WaitForSingleObject(RELEASE.load(Acquire) as usize as *mut _, u32::MAX) } != 0
    {
        ERROR.store(1, Release);
        return true;
    }
    FLAGS.load(Acquire) & 2 != 0
}
/// Actual pool data free returned; its owner and adapter output Frame still live.
pub fn after_opus_pool_data_free(generation:u64)->bool {
    if FLAGS.load(Acquire)&16384==0 || GENERATION.load(Acquire)!=generation{return false;}
    AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
    if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0 || unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}
    FLAGS.load(Acquire)&2!=0
}
pub fn after_pool_control_free(generation:u64,site:u32)->bool{
 let bit=match site{8=>32768,9=>65536,_=>return false};if FLAGS.load(Acquire)&bit==0||GENERATION.load(Acquire)!=generation{return false;}
 AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}
pub fn after_frame_pool_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&131072==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}
pub fn after_buffer_reference_free(generation:u64,site:u32)->bool{
 let bit=if site==11{262144}else{524288};
 if FLAGS.load(Acquire)&bit==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}
pub fn after_cow_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&1048576==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}
pub fn after_packet_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&2097152==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}
/// Quiescent fixture owner only; handles stay alive until its close thread joins.
/// action1 arms original Io deallocation (flags0/2) or post-Frame-free (flags4/6);
/// flags8/10 hold after MD5 free, flags16/18 after AVIO context free;
/// action0 returns16/24/32/40 version1/2/3/4 scalar facts;
/// action2 clears fixture handle references after the joined call completes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kp_s1a_verify(
    action: u32,
    generation: u64,
    entered: u64,
    release: u64,
    flags: u32,
    out: *mut u64,
    capacity: u32,
) -> u32 {
    crate::boundary(|| {
        if action==5 {
            if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}
            return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Ogg absent"))?.assembly_control(2,std::ptr::null_mut()).map(|_|OK));
        }
        if action==4 {
            if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}
            return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Packet absent"))?.verification_packet_successor().map(|_|OK));
        }
        if action==3 {
            if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}
            return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"COW frame absent"))?.owned_frame_cow().map(|_|OK));
        }
        if action == 1 {
            let c = crate::OWNER.verification_counts();
            if c.generation != generation
                || if flags&67108864!=0 {c.count!=0 || c.pending!=0 || c.packet.current_nonce!=0} else {c.count!=1 || c.pending!=0}
                || (flags & 4 != 0 && (c.frames.count != 1 || c.frames.pending != 0))
                || (flags & 8 != 0 && (c.md5.count != 1 || c.md5.pending != 0))
                || (flags & 16 != 0 && (c.avio.count != 1 || c.avio.pending != 0))
                || (flags & 32 != 0 && c.buffers.counts.count != 1)
                || (flags & 64 != 0 && c.format.count != 1)
                || (flags & 128 != 0 && c.codec.count != 1)
                || (flags & 256 != 0 && c.opus.counts.count != 1)
                || (flags & 512 != 0 && c.common.counts.count != 1)
                || (flags & 1024 != 0 && c.common.children.0[0].counts.count != 1)
                || (flags & 2048 != 0 && c.common.children.0[1].counts.count != 1)
                || (flags & 4096 != 0 && c.common.children.0[2].counts.count != 1)
                || (flags & 8192 != 0 && c.common.children.0[3].counts.count != 1)
                || (flags & 16384 != 0 && (c.opus_pools.data_count()!=1 || c.opus_pools.counts().2!=0))
                || (flags & 32768 != 0 && c.opus_pools.pools.iter().map(|p|p.root.counts.count).sum::<usize>()!=1)
                || (flags & 65536 != 0 && c.opus_pools.pools.iter().flat_map(|p|p.entries.iter()).map(|t|t.counts.count).sum::<usize>()!=1)
                || (flags & 131072 != 0 && (c.frame_pool.ticket.counts.count!=1||c.frame_pool.ticket.counts.pending!=0))
                || (flags & 786432 != 0 && (c.opus_pools.reference_counts().1==0||c.opus_pools.reference_counts().2!=0))
                || (flags&1048576!=0&&(c.opus_pools.cow_counts().1!=1||c.opus_pools.cow_counts().2!=0))
                || (flags&4225761280!=0&&c.packet.current_nonce==0)
                || (flags&134217728!=0 && c.ogg_structures.counts(26)!=(448,1,0))
                || (flags&268435456!=0 && c.ogg_structures.counts(27)!=(480,1,0))
                || (flags&536870912!=0&&c.ogg_controls.counts(28).1!=1)
                || (flags&1073741824!=0&&c.codec_extradata.counts().1!=1)
                || (flags&2147483648!=0&&c.packet_properties.counts().1!=1)
                || (flags&1!=0&&c.packet_skip.counts()!=(74,1,0))
                || flags & !4294967295 != 0
                || (flags & 4294967293).count_ones() > 1
                || crate::OWNER.diagnostic(generation).is_err()
                || entered == 0
                || release == 0
            {
                return INVALID;
            }
            ENTERED.store(entered, Relaxed);
            RELEASE.store(release, Relaxed);
            FLAGS.store(u64::from(flags), Relaxed);
            BEFORE.store(0, Relaxed);
            AFTER.store(0, Relaxed);
            ERROR.store(0, Relaxed);
            GENERATION.store(generation, Release);
            return OK;
        }
        if action == 2 {
            GENERATION.store(0, Release);
            ENTERED.store(0, Release);
            RELEASE.store(0, Release);
            return OK;
        }
        if action==8{if entered!=0||release!=0||!matches!(flags,1|2)||!out.is_null()||capacity!=0{return INVALID;}return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Packet absent"))?.ownerless_cleanup_control(flags).map(|_|OK));}
        if action==31{let site=flags>>8;let c=crate::OWNER.verification_counts();if c.generation!=generation||!((91..=97).contains(&site)&&c.demux_tables.site_counts(site).1!=0||(98..=103).contains(&site)&&crate::OWNER.verification_tx_count(site-97)!=0||(104..=105).contains(&site)&&c.format_packets.rows[(site-104)as usize].counts.count==1||site==106&&c.format_private.ticket.counts.count==1&&c.format_private.ticket.status==2||site==107&&c.mov_stream_private.enabled&&c.mov_stream_private.rows.iter().any(|r|r.ticket.status==2&&r.ticket.counts.count==1)||site==108&&c.format_default.phase==3&&c.format_default.status==2&&c.format_default.counts.count==1&&!c.format_default.dead&&c.format_default.work_done||site==109&&c.format_url.phase==3&&c.format_url.status==2&&c.format_url.counts.count==1&&!c.format_url.dead&&c.format_url.work_done)||entered==0||release==0||!matches!(flags&255,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<55)|((site as u64)<<56)|u64::from(flags&255),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==30{let site=flags>>8;let c=crate::OWNER.verification_counts();if c.generation!=generation||!(87..=90).contains(&site)||c.stream_objects.site_counts(site).1==0||entered==0||release==0||!matches!(flags&255,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<55)|((site as u64)<<56)|u64::from(flags&255),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==29{let site=flags>>8;let c=crate::OWNER.verification_counts();let valid=match site{80=>c.mov_framepool.counts().1>0,81=>c.mov_pcm.owner_counts().1>0,82=>c.mov_pcm.data_counts().1>0,83..=86=>c.mov_controls.site_counts(site).1>0,_=>false};if c.generation!=generation||!valid||entered==0||release==0||!matches!(flags&255,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<53)|((site as u64)<<56)|u64::from(flags&255),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==28{let site=flags>>8;let c=crate::OWNER.verification_counts();let valid=match site{74=>c.flac_pcm.owner_counts().1>0,75=>c.flac_pcm.data_counts().1>0,76..=79=>c.flac_controls.site_counts(site).1>0,_=>false};if c.generation!=generation||!valid||entered==0||release==0||!matches!(flags&255,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<54)|((site as u64)<<56)|u64::from(flags&255),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==27{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.flac_framepool.counts().1==0||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<53)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==26{let site=flags>>8;let c=crate::OWNER.verification_counts();if c.generation!=generation||!matches!(site,71|72)||!c.wavpack_arrays.roots.iter().any(|r|r.site==site&&r.ticket.status==2)||entered==0||release==0||!matches!(flags&255,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<52)|((site as u64)<<56)|u64::from(flags&255),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==25{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.wavpack_framepool.counts().1==0||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<51)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==24{let site=flags>>8;let c=crate::OWNER.verification_counts();if c.generation!=generation||!(66..=69).contains(&site)||c.wavpack_controls.site_counts(site).1==0||entered==0||release==0||!matches!(flags&255,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<50)|((site as u64)<<56)|u64::from(flags&255),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==23{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.wavpack_pcm.data_counts().1==0||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<49)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==22{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.wavpack_table.counts()!=(8,1,0)||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<48)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==21{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.wavpack_blocks.rows[0].status!=2||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<39)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==20{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.flac_scratch.rows[0].status!=2||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<38)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==19{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.alac_scratch.rows[0].status!=2||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<37)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==18{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.aac_elements.counts()!=(554432,1,0)||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<36)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==17{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.codec_private.ticket.status!=2||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<35)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==16{let site=flags>>8;let c=crate::OWNER.verification_counts();if c.generation!=generation||!matches!(site,33|34|35)||c.frame_backing.counts(site)!=([10,88,64][(site-33)as usize],1,0)||entered==0||release==0||!matches!(flags&255,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<34)|((site as u64)<<40)|u64::from(flags&255),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==15{if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Frame absent"))?.frame_array_successor_attach_control().map(|_|OK));}
        if action==14{if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Frame absent"))?.frame_array_attach_control().map(|_|OK));}
        if action==13{let c=crate::OWNER.verification_counts();if c.generation!=generation||!matches!(c.frame_array.counts(),(8,1,0)|(16,1,0))||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<33)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==12{if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Frame absent"))?.frame_descriptor_attach_control().map(|_|OK));}
        if action==11{let c=crate::OWNER.verification_counts();if c.generation!=generation||c.frame_descriptor.counts()!=(40,1,0)||entered==0||release==0||!matches!(flags,0|2)||!out.is_null()||capacity!=0{return INVALID;}ENTERED.store(entered,Relaxed);RELEASE.store(release,Relaxed);FLAGS.store((1u64<<32)|u64::from(flags),Relaxed);BEFORE.store(0,Relaxed);AFTER.store(0,Relaxed);ERROR.store(0,Relaxed);GENERATION.store(generation,Release);return OK;}
        if action==9{if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Packet absent"))?.packet_props_replace_control().map(|_|OK));}
        if action==7{if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Packet absent"))?.packet_copy_replace_control().map(|_|OK));}
        if action==6{if entered!=0||release!=0||flags!=0||!out.is_null()||capacity!=0{return INVALID;}return crate::OWNER.serial(generation,|_,st|st.decoder.as_mut().ok_or(crate::decode::Fault::new(INVALID,"Packet absent"))?.packet_property_fetch().map(|_|OK));}
        if action != 0 || out.is_null() || !matches!(capacity, 16 | 24 | 32 | 40 | 56 | 64 | 72 | 88 | 104 | 152 | 176 | 200 | 216 | 232 | 248 | 280 | 296 | 312 | 344 | 360 | 400 | 416 | 448 | 480 | 512 | 544 | 576 | 608 | 672 | 704 | 736 | 768 | 800 | 832 | 864 | 928 | 992 | 1024 | 1056 | 1088 | 1152 | 1248 | 1280 | 1344) {
            return INVALID;
        }
        let c = crate::OWNER.verification_counts();
          let mut wv_array_view=[64,1,0,0,0,0,0,0];
          if capacity>=1056&&unsafe{crate::wavpack_arrays::kp_wv_array_view_v1(&mut wv_array_view)}!=0{return POISONED;}
        let snapshot = crate::OWNER.diagnostic(generation);
        let primary = snapshot.as_ref().ok().and_then(|s| s.fault);
        let cleanup = snapshot.as_ref().ok().and_then(|s| s.cleanup);
        let mut registry=[64,1,0,0,0,0,0,0];if unsafe{crate::packet_properties::kp_packet_properties_registry_view_v1(&mut registry)}!=0{return POISONED;}
        let mut frame_registry=[64,1,0,0,0,0,0,0];if unsafe{crate::frame_descriptor::kp_frame_property_view_v1(&mut frame_registry)}!=0{return POISONED;}
        let mut array_registry=[64,1,0,0,0,0,0,0];if unsafe{crate::frame_array::kp_frame_array_view_v1(&mut array_registry)}!=0{return POISONED;}
        let row = [
            if capacity == 16 {
                1
            } else if capacity == 24 {
                2
            } else if capacity == 32 {
                3
            } else if capacity == 40 {
                4
            } else if capacity == 56 {
                5
            } else if capacity == 64 {
                6
            } else if capacity==72 {
                7
            } else if capacity==88 {
                8
            } else if capacity==104 {9} else if capacity==152 {10} else if capacity==176 {11} else if capacity==200 {12} else if capacity==216 {13} else if capacity==232 {14} else if capacity==248 {15} else if capacity==280 {16} else if capacity==296 {17} else if capacity==312 {18} else if capacity==344 {19} else if capacity==360 {20} else if capacity==400 {21} else if capacity==416 {22} else if capacity==448 {23} else if capacity==480 {24} else if capacity==512 {26} else if capacity==544 {27}else if capacity==576{28}else if capacity==608{29}else if capacity==672{30}else if capacity==704{31}else if capacity==736{32}else if capacity==768{33}else if capacity==800{34}else if capacity==832{35}else if capacity==864{36}else if capacity==928{37}else if capacity==992{38}else if capacity==1024{39}else if capacity==1056{40}else if capacity==1088{41}else if capacity==1152{42}else if capacity==1248{43}else if capacity==1280{44}else{45},
            c.generation,
            c.bytes as u64,
            c.count as u64,
            c.pending as u64,
            c.peak_bytes as u64,
            c.peak_count as u64,
            BEFORE.load(Acquire),
            AFTER.load(Acquire),
            ERROR.load(Acquire),
            primary.map_or(0, |e| u64::from(e.status)),
            primary.map_or(0, |e| e.cause),
            primary.map_or(0, |e| e.native as i64 as u64),
            cleanup.map_or(0, |e| u64::from(e.status)),
            std::mem::size_of::<crate::slot::Slot>() as u64,
            crate::decode::io_layout().size() as u64,
            c.frames.bytes as u64,
            c.frames.count as u64,
            c.frames.pending as u64,
            c.frames.peak_bytes as u64,
            c.frames.peak_count as u64,
            c.faulted as u64,
            std::mem::size_of::<crate::State>() as u64,
            crate::frame_root::root_bytes() as u64,
            c.md5.bytes as u64,
            c.md5.count as u64,
            c.md5.pending as u64,
            c.md5.peak_bytes as u64,
            c.md5.peak_count as u64,
            crate::md5_root::root_bytes() as u64,
            56,
            0,
            c.avio.bytes as u64,
            c.avio.count as u64,
            c.avio.pending as u64,
            c.avio.peak_bytes as u64,
            c.avio.peak_count as u64,
            crate::avio_root::root_bytes() as u64,
            56,
            0,
            c.buffers.counts.bytes as u64,
            c.buffers.counts.count as u64,
            c.buffers.counts.pending as u64,
            c.buffers.counts.peak_bytes as u64,
            c.buffers.counts.peak_count as u64,
            c.buffers.counts.allocations,
            c.buffers.counts.retirements,
            c.buffers.counts.refused_commit_frees,
            c.buffers.fault.map_or(0, |f| u64::from(f.status)),
            crate::avio_buffers::GRANT as u64,
            crate::avio_buffers::REQUEST_MAX as u64,
            crate::avio_buffers::COUNT_MAX as u64,
            std::mem::size_of::<crate::avio_buffers::Buffers>() as u64,
            56,
            0,
            0,
            c.format.bytes as u64,
            c.format.count as u64,
            c.format.pending as u64,
            c.format.peak_bytes as u64,
            c.format.peak_count as u64,
            crate::format_root::root_bytes() as u64,
            56,
            0,
            c.codec.bytes as u64,
            c.codec.count as u64,
            c.codec.pending as u64,
            c.codec.peak_bytes as u64,
            c.codec.peak_count as u64,
            crate::codec_root::root_bytes() as u64,
            56,
            0,
            c.opus.counts.bytes as u64,c.opus.counts.count as u64,c.opus.counts.pending as u64,
            c.opus.counts.peak_bytes as u64,c.opus.counts.peak_count as u64,
            c.opus.creates,c.opus.frees,c.opus.refused_commit_frees,
            c.opus_control.bytes as u64,c.opus_control.count as u64,c.opus_control.pending as u64,
            unsafe{crate::opus_state::kp_libopus_control_size()} as u64,
            std::mem::size_of::<crate::opus_state::OpusState>() as u64,
            c.opus.primary.map_or(0,|f|u64::from(f.status)),c.opus.retirement.map_or(0,|f|u64::from(f.status)),0,
            c.common.counts.bytes as u64,c.common.counts.count as u64,c.common.counts.pending as u64,c.common.counts.peak_bytes as u64,c.common.counts.peak_count as u64,c.common.nonce,c.common.parent as u64,c.common.pointer as u64,c.common.phase as u64,c.common.status as u64,c.common.opens,c.common.creates,c.common.frees,c.common.refused_commit_frees,c.first_codec_retirement.map_or(0,|f|u64::from(f.status)),crate::common_root::REQUEST as u64,
            c.common.children.0[0].counts.bytes as u64,c.common.children.0[0].counts.count as u64,c.common.children.0[0].counts.pending as u64,c.common.children.0[0].counts.peak_bytes as u64,c.common.children.0[0].counts.peak_count as u64,c.common.children.0[0].reserve_calls,c.common.children.0[0].creates,c.common.children.0[0].frees,c.common.children.0[0].refused_commit_frees,c.common.children.0[0].pointer as u64,c.common.children.0[0].status as u64,416,
            c.common.children.0[1].counts.bytes as u64,c.common.children.0[1].counts.count as u64,c.common.children.0[1].counts.pending as u64,c.common.children.0[1].counts.peak_bytes as u64,c.common.children.0[1].counts.peak_count as u64,c.common.children.0[1].reserve_calls,c.common.children.0[1].creates,c.common.children.0[1].frees,c.common.children.0[1].refused_commit_frees,c.common.children.0[1].pointer as u64,c.common.children.0[1].status as u64,104,
            c.common.children.0[2].counts.bytes as u64,c.common.children.0[2].counts.count as u64,c.common.children.0[2].counts.pending as u64,c.common.children.0[2].counts.peak_bytes as u64,c.common.children.0[2].counts.peak_count as u64,c.common.children.0[2].reserve_calls,c.common.children.0[2].creates,c.common.children.0[2].frees,c.common.children.0[2].refused_commit_frees,c.common.children.0[2].pointer as u64,c.common.children.0[2].status as u64,104,
            c.common.children.0[3].counts.bytes as u64,c.common.children.0[3].counts.count as u64,c.common.children.0[3].counts.pending as u64,c.common.children.0[3].counts.peak_bytes as u64,c.common.children.0[3].counts.peak_count as u64,c.common.children.0[3].reserve_calls,c.common.children.0[3].creates,c.common.children.0[3].frees,c.common.children.0[3].refused_commit_frees,c.common.children.0[3].pointer as u64,c.common.children.0[3].status as u64,104,

            c.opus_pools.counts().0 as u64,c.opus_pools.counts().1 as u64,c.opus_pools.counts().2 as u64,
            c.opus_pools.creates,c.opus_pools.frees,c.opus_pools.owner_creates,c.opus_pools.owner_frees,c.opus_pools.pending_frees,
            c.opus_pools.peak_bytes as u64,c.opus_pools.peak_data_count as u64,c.opus_pools.peak_owner_count as u64,
            c.opus_pools.pools.iter().map(|p|p.owner.counts.bytes).sum::<usize>() as u64,
            c.opus_pools.pools.iter().map(|p|p.owner.counts.count).sum::<usize>() as u64,
            c.opus_pools.pools.iter().map(|p|p.owner.counts.pending).sum::<usize>() as u64,
            c.opus_pools.pools.iter().flat_map(|p|p.data.iter()).map(|t|t.counts.bytes).sum::<usize>() as u64,
            c.opus_pools.data_count() as u64,
            c.opus_pools.pools.iter().flat_map(|p|p.data.iter()).map(|t|t.counts.pending).sum::<usize>() as u64,
            c.opus_pools.primary.map_or(0,|f|u64::from(f.status)),c.opus_pools.retirement.map_or(0,|f|u64::from(f.status)),
            std::mem::size_of::<crate::opus_pool::Pools>() as u64,48,184320,crate::opus_pool::GRANT as u64,0,
            c.opus_pools.controls_counts().0 as u64,c.opus_pools.controls_counts().1 as u64,c.opus_pools.controls_counts().2 as u64,
            c.opus_pools.root_creates,c.opus_pools.root_frees,c.opus_pools.entry_creates,c.opus_pools.entry_frees,
            c.opus_pools.pools.iter().map(|p|p.root.counts.bytes).sum::<usize>() as u64,
            c.opus_pools.pools.iter().map(|p|p.root.counts.count).sum::<usize>() as u64,
            c.opus_pools.pools.iter().map(|p|p.root.counts.pending).sum::<usize>() as u64,
            c.opus_pools.pools.iter().flat_map(|p|p.entries.iter()).map(|t|t.counts.bytes).sum::<usize>() as u64,
            c.opus_pools.pools.iter().flat_map(|p|p.entries.iter()).map(|t|t.counts.count).sum::<usize>() as u64,
            c.opus_pools.pools.iter().flat_map(|p|p.entries.iter()).map(|t|t.counts.pending).sum::<usize>() as u64,
            72,crate::pool_controls::ROOT as u64,crate::pool_controls::ENTRY as u64,crate::pool_controls::GRANT as u64,crate::pool_controls::TOTAL as u64,
            std::mem::size_of::<crate::opus_pool::Pools>() as u64,0,0,0,0,0,
            c.frame_pool.ticket.counts.bytes as u64,c.frame_pool.ticket.counts.count as u64,c.frame_pool.ticket.counts.pending as u64,
            c.frame_pool.ticket.counts.peak_bytes as u64,c.frame_pool.ticket.counts.peak_count as u64,c.frame_pool.creates,c.frame_pool.frees,
            c.frame_pool.nonce,c.frame_pool.parent as u64,c.frame_pool.ticket.pointer as u64,c.frame_pool.ticket.status as u64,
            crate::frame_pool::REQUEST as u64,std::mem::size_of::<crate::frame_pool::FramePool>() as u64,64,104,40,
            c.opus_pools.pools.iter().flat_map(|p|p.buffers.iter()).map(|t|t.counts.bytes as u64).sum(),
            c.opus_pools.pools.iter().flat_map(|p|p.buffers.iter()).map(|t|t.counts.count as u64).sum(),
            c.opus_pools.pools.iter().flat_map(|p|p.buffers.iter()).map(|t|t.counts.pending as u64).sum(),
            c.opus_pools.pools.iter().flat_map(|p|p.refs.iter()).map(|t|t.counts.bytes as u64).sum(),
            c.opus_pools.pools.iter().flat_map(|p|p.refs.iter()).map(|t|t.counts.count as u64).sum(),
            c.opus_pools.pools.iter().flat_map(|p|p.refs.iter()).map(|t|t.counts.pending as u64).sum(),
            c.opus_pools.buffer_creates,c.opus_pools.buffer_frees,c.opus_pools.ref_creates,c.opus_pools.ref_frees,
            crate::buffer_refs::BUFFER as u64,crate::buffer_refs::REFERENCE as u64,10,10,
            std::mem::size_of::<crate::slot::Slot>() as u64,std::mem::size_of::<crate::opus_pool::Pools>() as u64,
            c.opus_pools.cow_counts().0 as u64,c.opus_pools.cow_counts().1 as u64,c.opus_pools.cow_counts().2 as u64,
            c.opus_pools.cow_peak_bytes,c.opus_pools.cow_creates,c.opus_pools.cow_frees,c.opus_pools.cow_pending_frees,
            crate::cow::MAX_REQUEST as u64,10,5,5,4,std::mem::size_of::<crate::slot::Slot>() as u64,std::mem::size_of::<crate::opus_pool::Pools>() as u64,0,0,
            c.packet.counts(16).0 as u64,c.packet.counts(16).1 as u64,c.packet.counts(16).2 as u64,
            c.packet.counts(17).0 as u64,c.packet.counts(17).1 as u64,c.packet.counts(17).2 as u64,
            c.packet.counts(18).0 as u64,c.packet.counts(18).1 as u64,c.packet.counts(18).2 as u64,
            c.packet.data_creates,c.packet.data_frees,c.packet.buffer_creates,c.packet.buffer_frees,c.packet.ref_creates,c.packet.ref_frees,c.packet.pending_frees,
            c.packet.bindings,c.packet.parents,c.packet.next_nonce,c.packet.current_nonce,
            crate::packet_payload::MAX_REQUEST as u64,crate::packet_payload::MAX_PAYLOAD as u64,4,16,18,
            std::mem::size_of::<crate::packet_payload::Packets>() as u64,std::mem::size_of::<crate::slot::Slot>() as u64,std::mem::size_of::<crate::State>() as u64,632,c.packet.rows.iter().filter(|r|r.phase==1).count() as u64,40,48,
            c.packet.counts(19).0 as u64,c.packet.counts(19).1 as u64,c.packet.counts(19).2 as u64,
            crate::packet_payload::MAX_SUCCESSOR as u64,9,8,std::mem::size_of::<crate::packet_payload::Packets>() as u64,std::mem::size_of::<crate::slot::Slot>() as u64,
            crate::packet_payload::GRANT as u64,c.packet.data_counts().0 as u64,c.packet.data_counts().1 as u64,c.packet.data_counts().2 as u64,18,18,18,0,
            c.assembly.counts().0 as u64,c.assembly.counts().1 as u64,c.assembly.counts().2 as u64,c.assembly.creates,c.assembly.frees,c.assembly.pending_frees,c.assembly.peak_bytes as u64,c.assembly.peak_count as u64,
            crate::ogg_assembly::MAX_REQUEST as u64,crate::ogg_assembly::COUNT as u64,crate::ogg_assembly::GRANT as u64,std::mem::size_of::<crate::ogg_assembly::Assembly>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,65371,0,64,
            c.ogg_controls.counts(23).0 as u64,c.ogg_controls.counts(23).1 as u64,c.ogg_controls.counts(23).2 as u64,c.ogg_controls.counters[0].creates,c.ogg_controls.counters[0].frees,c.ogg_controls.counters[0].pending_frees,
            c.ogg_controls.counts(24).0 as u64,c.ogg_controls.counts(24).1 as u64,c.ogg_controls.counts(24).2 as u64,c.ogg_controls.counters[1].creates,c.ogg_controls.counters[1].frees,c.ogg_controls.counters[1].pending_frees,
            40,16,1,1,222471,std::mem::size_of::<crate::ogg_controls::Controls>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,0,0,0,0,0,0,0,0,0,0,0,0,0,
            c.ogg_controls.counts(25).0 as u64,c.ogg_controls.counts(25).1 as u64,c.ogg_controls.counts(25).2 as u64,c.ogg_controls.counters[2].creates,c.ogg_controls.counters[2].frees,c.ogg_controls.counters[2].pending_frees,65025,1,222471,384,14432,0,0,0,0,0,
            c.ogg_structures.counts(26).0 as u64,c.ogg_structures.counts(26).1 as u64,c.ogg_structures.counts(26).2 as u64,c.ogg_structures.counters[0].creates,c.ogg_structures.counters[0].frees,c.ogg_structures.counters[0].pending_frees,c.ogg_structures.counters[0].consumes,c.ogg_structures.counters[0].peak_bytes as u64,c.ogg_structures.counters[0].peak_count as u64,
            c.ogg_structures.counts(27).0 as u64,c.ogg_structures.counts(27).1 as u64,c.ogg_structures.counts(27).2 as u64,c.ogg_structures.counters[1].creates,c.ogg_structures.counters[1].frees,c.ogg_structures.counters[1].pending_frees,c.ogg_structures.counters[1].consumes,c.ogg_structures.counters[1].peak_bytes as u64,c.ogg_structures.counters[1].peak_count as u64,
            448,480,32,2,3,2336,std::mem::size_of::<crate::ogg_structures::Structures>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,222471,0,0,0,0,0,0,0,0,0,0,0,0,0,
            c.ogg_controls.counts(28).0 as u64,c.ogg_controls.counts(28).1 as u64,c.ogg_controls.counts(28).2 as u64,c.ogg_controls.counters[3].creates,c.ogg_controls.counters[3].frees,c.ogg_controls.counters[3].pending_frees,65025,64,65089,1,384,14432,222471,0,0,0,
            c.codec_extradata.counts().0 as u64,c.codec_extradata.counts().1 as u64,c.codec_extradata.counts().2 as u64,c.codec_extradata.creates,c.codec_extradata.frees,c.codec_extradata.pending_frees,65089,1,104,14432,222471,65089,130178,c.codec_extradata.nonce,c.codec_extradata.format as u64,c.codec_extradata.codec as u64,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,

            c.packet_properties.counts().0 as u64,c.packet_properties.counts().1 as u64,c.packet_properties.counts().2 as u64,c.packet_properties.creates,c.packet_properties.frees,c.packet_properties.pending_frees,c.packet_properties.consumes,c.packet_properties.peak_bytes as u64,c.packet_properties.peak_count as u64,24,40,960,10,12,2,23040,1792,14432,222471,u64::from(c.packet_properties.retirement_failed),0,0,0,0,0,0,0,0,0,0,0,0,

            c.packet_skip.counts().0 as u64,c.packet_skip.counts().1 as u64,c.packet_skip.counts().2 as u64,c.packet_skip.creates,c.packet_skip.frees,c.packet_skip.pending_frees,c.packet_skip.replacement_reserves,c.packet_skip.peak_bytes as u64,c.packet_skip.peak_count as u64,10,64,74,10,11,2,1628,1648,14432,222471,u64::from(c.packet_skip.retirement_failed),c.packet_properties.copy_reserves,c.packet_skip.copy_reserves,64,74,12,0,0,0,0,0,0,0,

            registry[0],registry[1],registry[2],registry[3],registry[4],registry[5],registry[6],registry[7],1744,24,72,14432,16848,222471,23040,1628,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,
             c.frame_descriptor.counts().0 as u64,c.frame_descriptor.counts().1 as u64,c.frame_descriptor.counts().2 as u64,c.frame_descriptor.creates,c.frame_descriptor.frees,c.frame_descriptor.pending_frees,c.frame_descriptor.peak_bytes as u64,c.frame_descriptor.peak_count as u64,u64::from(c.frame_descriptor.retirement_failed),40,2,4,160,352,14432,272,16848,222471,frame_registry[2],frame_registry[3],frame_registry[4],frame_registry[5],frame_registry[6],0,0,0,0,0,0,0,0,0,
             c.frame_array.counts().0 as u64,c.frame_array.counts().1 as u64,c.frame_array.counts().2 as u64,c.frame_array.creates,c.frame_array.frees,c.frame_array.pending_frees,c.frame_array.consumes,c.frame_array.peak_bytes as u64,c.frame_array.peak_count as u64,u64::from(c.frame_array.retirement_failed),16,2,3,6,96,496,448,14432,16896,222519,array_registry[2],array_registry[3],array_registry[4],array_registry[5],array_registry[6],0,0,0,0,0,0,0,
             c.frame_backing.counts(33).0 as u64,c.frame_backing.counts(33).1 as u64,c.frame_backing.counts(33).2 as u64,
             c.frame_backing.counts(34).0 as u64,c.frame_backing.counts(34).1 as u64,c.frame_backing.counts(34).2 as u64,
             c.frame_backing.counts(35).0 as u64,c.frame_backing.counts(35).1 as u64,c.frame_backing.counts(35).2 as u64,
             c.frame_backing.counters[0].creates,c.frame_backing.counters[1].creates,c.frame_backing.counters[2].creates,
             c.frame_backing.counters[0].frees,c.frame_backing.counters[1].frees,c.frame_backing.counters[2].frees,
             c.frame_backing.counters[0].pending_frees,c.frame_backing.counters[1].pending_frees,c.frame_backing.counters[2].pending_frees,
             c.frame_backing.counters[0].peak_bytes as u64,c.frame_backing.counters[1].peak_bytes as u64,c.frame_backing.counters[2].peak_bytes as u64,
             c.frame_backing.counters[0].peak_count as u64,c.frame_backing.counters[1].peak_count as u64,c.frame_backing.counters[2].peak_count as u64,
             c.frame_backing.retirement_failed as u64,10,88,64,6,3,2,1356,1568,16000,18464,223875,
             0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,

             c.codec_private.ticket.counts.bytes as u64,c.codec_private.ticket.counts.count as u64,c.codec_private.ticket.counts.pending as u64,
             c.codec_private.parent as u64,c.codec_private.serial,c.codec_private.ticket.pointer as u64,c.codec_private.ticket.status as u64,
             c.codec_private.creates,c.codec_private.frees,c.codec_private.rollbacks,c.codec_private.retirement_failed as u64,
             112,16160,1576,18624,35456,152,264,72,0,0,0,0,0,0,0,0,0,0,0,0,0,

             c.aac_elements.counts().0 as u64,c.aac_elements.counts().1 as u64,c.aac_elements.counts().2 as u64,
             c.aac_elements.creates,c.aac_elements.frees,c.aac_elements.rollbacks,c.aac_elements.pending_frees,
             c.aac_elements.peak_bytes as u64,c.aac_elements.peak_count as u64,c.aac_elements.retirement_failed as u64,c.aac_elements.nonce,c.aac_elements.parent as u64,
             554432,256,141934592,14472,30632,1576,33096,1,0,0,0,0,0,0,0,0,0,0,0,0,

             c.alac_scratch.counts().0 as u64,c.alac_scratch.counts().1 as u64,c.alac_scratch.counts().2 as u64,
             c.alac_scratch.creates,c.alac_scratch.frees,c.alac_scratch.rollbacks,c.alac_scratch.pending_frees,
             c.alac_scratch.peak_bytes as u64,c.alac_scratch.peak_count as u64,c.alac_scratch.retirement_failed as u64,
             c.alac_scratch.nonce,c.alac_scratch.parent as u64,c.alac_scratch.base_bytes as u64,
             6,8388608,50331520,480,31112,1576,33576,1,3,2,64,0,0,0,0,0,0,0,0,

             c.flac_scratch.counts().0 as u64,c.flac_scratch.counts().1 as u64,c.flac_scratch.counts().2 as u64,c.flac_scratch.creates,c.flac_scratch.frees,c.flac_scratch.rollbacks,c.flac_scratch.pending_frees,c.flac_scratch.peak_bytes as u64,c.flac_scratch.peak_count as u64,c.flac_scratch.retirement_failed as u64,c.flac_scratch.nonce,c.flac_scratch.parent as u64,c.flac_scratch.next_serial as u64,2228256,557088,5013600,376,31488,1576,33952,272,2,1,24,0,0,0,0,0,0,0,0,
             c.wavpack_blocks.counts().0 as u64,c.wavpack_blocks.counts().1 as u64,c.wavpack_blocks.counts().2 as u64,c.wavpack_blocks.creates,c.wavpack_blocks.frees,c.wavpack_blocks.rollbacks,c.wavpack_blocks.pending_frees,c.wavpack_blocks.peak_bytes as u64,c.wavpack_blocks.peak_count as u64,c.wavpack_blocks.retirement_failed as u64,c.wavpack_blocks.nonce,c.wavpack_blocks.parent as u64,c.wavpack_blocks.used as u64,68464,18,1232352,std::mem::size_of::<crate::wavpack_blocks::Blocks>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,1576,(std::mem::size_of::<crate::slot::Slot>()+2464)as u64,72,1,0,0,0,0,0,0,0,0,0,0,
             c.wavpack_table.counts().0 as u64,c.wavpack_table.counts().1 as u64,c.wavpack_table.counts().2 as u64,c.wavpack_table.creates,c.wavpack_table.frees,c.wavpack_table.consumes,c.wavpack_table.rollbacks,c.wavpack_table.pending_frees,c.wavpack_table.peak_bytes as u64,c.wavpack_table.peak_count as u64,c.wavpack_table.retirement_failed as u64,c.wavpack_table.nonce,c.wavpack_table.parent as u64,c.wavpack_table.next_serial as u64,144,280,std::mem::size_of::<crate::wavpack_table::Table>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,1576,(std::mem::size_of::<crate::slot::Slot>()+2464)as u64,80,2,24,8,0,0,0,0,0,0,0,0,
             c.wavpack_pcm.counts().0 as u64,c.wavpack_pcm.counts().1 as u64,c.wavpack_pcm.counts().2 as u64,c.wavpack_pcm.owner_counts().0 as u64,c.wavpack_pcm.owner_counts().1 as u64,c.wavpack_pcm.owner_counts().2 as u64,c.wavpack_pcm.data_counts().0 as u64,c.wavpack_pcm.data_counts().1 as u64,c.wavpack_pcm.data_counts().2 as u64,c.wavpack_pcm.pool_creates,c.wavpack_pcm.pool_frees,c.wavpack_pcm.data_creates,c.wavpack_pcm.data_frees,c.wavpack_pcm.rollbacks,c.wavpack_pcm.pending_frees,c.wavpack_pcm.peak_bytes as u64,c.wavpack_pcm.peak_data as u64,c.wavpack_pcm.peak_pools as u64,c.wavpack_pcm.retirement_failed as u64,c.wavpack_pcm.next_serial as u64,56,56,600064,600120,3,36,21604488,2712,35608,1576,38072,80,10801152,768,110705,72,48,24,18,150000,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,
             c.wavpack_controls.counts().0 as u64,c.wavpack_controls.counts().1 as u64,c.wavpack_controls.counts().2 as u64,c.wavpack_controls.site_counts(66).0 as u64,c.wavpack_controls.site_counts(66).1 as u64,c.wavpack_controls.site_counts(66).2 as u64,c.wavpack_controls.site_counts(67).0 as u64,c.wavpack_controls.site_counts(67).1 as u64,c.wavpack_controls.site_counts(67).2 as u64,c.wavpack_controls.site_counts(68).0 as u64,c.wavpack_controls.site_counts(68).1 as u64,c.wavpack_controls.site_counts(68).2 as u64,c.wavpack_controls.site_counts(69).0 as u64,c.wavpack_controls.site_counts(69).1 as u64,c.wavpack_controls.site_counts(69).2 as u64,c.wavpack_controls.creates[0],c.wavpack_controls.creates[1],c.wavpack_controls.creates[2],c.wavpack_controls.creates[3],c.wavpack_controls.frees[0],c.wavpack_controls.frees[1],c.wavpack_controls.frees[2],c.wavpack_controls.frees[3],c.wavpack_controls.peak[0] as u64,c.wavpack_controls.peak[1] as u64,c.wavpack_controls.peak[2] as u64,c.wavpack_controls.peak[3] as u64,c.wavpack_controls.peak_bytes as u64,c.wavpack_controls.rollbacks,c.wavpack_controls.pending_frees,c.wavpack_controls.retirement_failed as u64,c.wavpack_controls.next_serial as u64,120,136,96,72,3,36,36,72,13896,13128,48736,51200,784,110721,48,88,24,2952,7992,10944,40,0,0,0,0,0,0,0,0,0,0,0,
             c.wavpack_framepool.counts().0 as u64,c.wavpack_framepool.counts().1 as u64,c.wavpack_framepool.counts().2 as u64,c.wavpack_framepool.creates,c.wavpack_framepool.frees,c.wavpack_framepool.rollbacks,c.wavpack_framepool.pending_frees,c.wavpack_framepool.peak_bytes as u64,c.wavpack_framepool.peak_count as u64,c.wavpack_framepool.retirement_failed as u64,c.wavpack_framepool.next_serial as u64,216,2,432,280,49016,51480,800,110737,40,64,104,48,24,168,264,96,0,0,0,0,0,
             c.wavpack_arrays.counts().0 as u64,c.wavpack_arrays.counts().1 as u64,c.wavpack_arrays.counts().2 as u64,c.wavpack_arrays.creates,c.wavpack_arrays.frees,c.wavpack_arrays.rollbacks,c.wavpack_arrays.pending_frees,c.wavpack_arrays.peak_bytes as u64,c.wavpack_arrays.peak_count as u64,c.wavpack_arrays.retirement_failed as u64,c.wavpack_arrays.next_serial as u64,c.wavpack_arrays.consumes,672,std::mem::size_of::<crate::wavpack_arrays::Arrays>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,(std::mem::size_of::<crate::slot::Slot>()+2464+496)as u64,816,110753,496,6,3,144,80,24,std::mem::size_of::<crate::wavpack_arrays::Root>()as u64,wv_array_view[2],wv_array_view[3],wv_array_view[4],wv_array_view[5],wv_array_view[6],wv_array_view[7],0,
             c.flac_framepool.counts().0 as u64,c.flac_framepool.counts().1 as u64,c.flac_framepool.counts().2 as u64,c.flac_framepool.creates,c.flac_framepool.frees,c.flac_framepool.rollbacks,c.flac_framepool.pending_frees,c.flac_framepool.peak_bytes as u64,c.flac_framepool.peak_count as u64,c.flac_framepool.retirement_failed as u64,c.flac_framepool.next_serial as u64,216,2,432,std::mem::size_of::<crate::flac_framepool::FramePools>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,(std::mem::size_of::<crate::slot::Slot>()+2464+496)as u64,832,110769,40,64,104,48,24,0,0,0,0,0,0,0,0,
             c.flac_pcm.counts().0 as u64,c.flac_pcm.counts().1 as u64,c.flac_pcm.counts().2 as u64,c.flac_pcm.owner_counts().0 as u64,c.flac_pcm.owner_counts().1 as u64,c.flac_pcm.owner_counts().2 as u64,c.flac_pcm.data_counts().0 as u64,c.flac_pcm.data_counts().1 as u64,c.flac_pcm.data_counts().2 as u64,c.flac_pcm.pool_creates,c.flac_pcm.pool_frees,c.flac_pcm.data_creates,c.flac_pcm.data_frees,c.flac_pcm.rollbacks,c.flac_pcm.pending_frees,c.flac_pcm.peak_bytes as u64,c.flac_pcm.peak_data as u64,c.flac_pcm.peak_pools as u64,c.flac_pcm.next_serial as u64,c.flac_pcm.retirement_failed as u64,c.flac_pcm.blocked_retirement.is_some()as u64,56,56,2097152,2097208,4195368,std::mem::size_of::<crate::flac_pcm::PcmPools>()as u64,std::mem::size_of::<crate::slot::Slot>()as u64,(std::mem::size_of::<crate::slot::Slot>()+2960)as u64,864,110801,16,c.flac_controls.counts().0 as u64,c.flac_controls.counts().1 as u64,c.flac_controls.counts().2 as u64,c.flac_controls.site_counts(76).0 as u64,c.flac_controls.site_counts(76).1 as u64,c.flac_controls.site_counts(76).2 as u64,c.flac_controls.site_counts(77).0 as u64,c.flac_controls.site_counts(77).1 as u64,c.flac_controls.site_counts(77).2 as u64,c.flac_controls.site_counts(78).0 as u64,c.flac_controls.site_counts(78).1 as u64,c.flac_controls.site_counts(78).2 as u64,c.flac_controls.site_counts(79).0 as u64,c.flac_controls.site_counts(79).1 as u64,c.flac_controls.site_counts(79).2 as u64,c.flac_controls.creates[0],c.flac_controls.creates[1],c.flac_controls.creates[2],c.flac_controls.creates[3],c.flac_controls.frees[0],c.flac_controls.frees[1],c.flac_controls.frees[2],c.flac_controls.frees[3],c.flac_controls.peak[0]as u64,c.flac_controls.peak[1]as u64,c.flac_controls.peak[2]as u64,c.flac_controls.peak[3]as u64,c.flac_controls.retirement_failed as u64,c.flac_controls.next_serial as u64,6376,std::mem::size_of::<crate::flac_controls::Controls>()as u64,c.flac_controls.blocked_retirement.is_some()as u64,
             c.mov_framepool.counts().0 as u64,c.mov_framepool.counts().1 as u64,c.mov_framepool.counts().2 as u64,c.mov_framepool.creates,c.mov_framepool.frees,c.mov_framepool.rollbacks,c.mov_framepool.pending_frees,c.mov_framepool.peak_bytes as u64,c.mov_framepool.peak_count as u64,c.mov_framepool.next_serial as u64,c.mov_framepool.retirement_failed as u64,432,280,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,c.mov_pcm.counts().0 as u64,c.mov_pcm.counts().1 as u64,c.mov_pcm.counts().2 as u64,c.mov_pcm.owner_counts().0 as u64,c.mov_pcm.owner_counts().1 as u64,c.mov_pcm.owner_counts().2 as u64,c.mov_pcm.data_counts().0 as u64,c.mov_pcm.data_counts().1 as u64,c.mov_pcm.data_counts().2 as u64,c.mov_pcm.pool_creates,c.mov_pcm.pool_frees,c.mov_pcm.data_creates,c.mov_pcm.data_frees,c.mov_pcm.rollbacks,c.mov_pcm.pending_frees,c.mov_pcm.peak_bytes as u64,c.mov_pcm.peak_data as u64,c.mov_pcm.peak_pools as u64,c.mov_pcm.next_serial as u64,c.mov_pcm.retirement_failed as u64,c.mov_pcm.blocked_retirement.is_some()as u64,56,56,2097152,2097208,4195368,1464,65400,68360,912,110849,16,c.mov_controls.counts().0 as u64,c.mov_controls.counts().1 as u64,c.mov_controls.counts().2 as u64,c.mov_controls.site_counts(83).0 as u64,c.mov_controls.site_counts(83).1 as u64,c.mov_controls.site_counts(83).2 as u64,c.mov_controls.site_counts(84).0 as u64,c.mov_controls.site_counts(84).1 as u64,c.mov_controls.site_counts(84).2 as u64,c.mov_controls.site_counts(85).0 as u64,c.mov_controls.site_counts(85).1 as u64,c.mov_controls.site_counts(85).2 as u64,c.mov_controls.site_counts(86).0 as u64,c.mov_controls.site_counts(86).1 as u64,c.mov_controls.site_counts(86).2 as u64,c.mov_controls.creates[0],c.mov_controls.creates[1],c.mov_controls.creates[2],c.mov_controls.creates[3],c.mov_controls.frees[0],c.mov_controls.frees[1],c.mov_controls.frees[2],c.mov_controls.frees[3],c.mov_controls.peak[0]as u64,c.mov_controls.peak[1]as u64,c.mov_controls.peak[2]as u64,c.mov_controls.peak[3]as u64,c.mov_controls.retirement_failed as u64,c.mov_controls.next_serial as u64,6376,6120,c.mov_controls.blocked_retirement.is_some()as u64,
             c.stream_objects.counts().0 as u64,c.stream_objects.counts().1 as u64,c.stream_objects.counts().2 as u64,c.stream_objects.site_counts(87).0 as u64,c.stream_objects.site_counts(87).1 as u64,c.stream_objects.site_counts(87).2 as u64,c.stream_objects.site_counts(88).0 as u64,c.stream_objects.site_counts(88).1 as u64,c.stream_objects.site_counts(88).2 as u64,c.stream_objects.site_counts(89).0 as u64,c.stream_objects.site_counts(89).1 as u64,c.stream_objects.site_counts(89).2 as u64,c.stream_objects.site_counts(90).0 as u64,c.stream_objects.site_counts(90).1 as u64,c.stream_objects.site_counts(90).2 as u64,c.stream_objects.creates[0],c.stream_objects.creates[1],c.stream_objects.creates[2],c.stream_objects.creates[3],c.stream_objects.frees[0],c.stream_objects.frees[1],c.stream_objects.frees[2],c.stream_objects.frees[3],104,std::mem::size_of::<crate::slot::Slot>()as u64,(std::mem::size_of::<crate::slot::Slot>()+3064)as u64,928,110865,c.stream_objects.phase as u64,c.stream_objects.retirement_failed as u64,70400,std::mem::size_of::<crate::stream_objects::Streams>()as u64,
             c.demux_tables.counts().0 as u64,c.demux_tables.counts().1 as u64,c.demux_tables.counts().2 as u64,c.demux_tables.site_counts(91).0 as u64,c.demux_tables.site_counts(91).1 as u64,c.demux_tables.site_counts(91).2 as u64,c.demux_tables.site_counts(92).0 as u64,c.demux_tables.site_counts(92).1 as u64,c.demux_tables.site_counts(92).2 as u64,c.demux_tables.site_counts(93).0 as u64,c.demux_tables.site_counts(93).1 as u64,c.demux_tables.site_counts(93).2 as u64,c.demux_tables.site_counts(94).0 as u64,c.demux_tables.site_counts(94).1 as u64,c.demux_tables.site_counts(94).2 as u64,c.demux_tables.site_counts(95).0 as u64,c.demux_tables.site_counts(95).1 as u64,c.demux_tables.site_counts(95).2 as u64,c.demux_tables.site_counts(96).0 as u64,c.demux_tables.site_counts(96).1 as u64,c.demux_tables.site_counts(96).2 as u64,c.demux_tables.site_counts(97).0 as u64,c.demux_tables.site_counts(97).1 as u64,c.demux_tables.site_counts(97).2 as u64,c.demux_tables.creates[0],c.demux_tables.creates[1],c.demux_tables.creates[2],c.demux_tables.creates[3],c.demux_tables.creates[4],c.demux_tables.creates[5],c.demux_tables.creates[6],c.demux_tables.frees[0],c.demux_tables.frees[1],c.demux_tables.frees[2],c.demux_tables.frees[3],c.demux_tables.frees[4],c.demux_tables.frees[5],c.demux_tables.frees[6],c.demux_tables.rollbacks,c.demux_tables.pending_frees,c.demux_tables.consumes,c.demux_tables.peak_bytes as u64,c.demux_tables.peak_count as u64,c.demux_tables.retirement_failed as u64,c.demux_tables.next_serial as u64,c.demux_tables.mp4 as u64,512,crate::demux_tables::MP4_GRANT as u64,std::mem::size_of::<crate::demux_tables::Tables>()as u64,std::mem::size_of::<crate::demux_tables::Row>()as u64,195,std::mem::size_of::<crate::slot::Slot>()as u64,(std::mem::size_of::<crate::slot::Slot>()+3520)as u64,1072,121249,0,0,0,0,0,0,0,0,0,

        ];
        unsafe {
            if capacity as usize>row.len(){return INVALID;}
            std::ptr::copy_nonoverlapping(row.as_ptr(), out, capacity as usize);
        }
        OK
    })
}

pub fn after_packet_successor_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&4194304==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}

pub fn after_ogg_assembly_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&8388608==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}

pub fn after_ogg_control_free(generation:u64,site:u32)->bool{
 let bit=if site==28{536870912}else if site==23{16777216}else if site==24{33554432}else if site==25{67108864}else{return false;};if FLAGS.load(Acquire)&bit==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}

pub fn after_ogg_structure_free(generation:u64,site:u32)->bool{
 let bit=if site==26{134217728}else if site==27{268435456}else{return false;};if FLAGS.load(Acquire)&bit==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}

pub fn after_codec_extradata_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&1073741824==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}

pub fn after_packet_properties_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&2147483648==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}

pub fn after_packet_skip_free(generation:u64)->bool{
 if FLAGS.load(Acquire)&1==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);
 if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0
}

pub fn after_frame_descriptor_free(generation:u64)->bool{if FLAGS.load(Acquire)&(1u64<<32)==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0}

pub fn after_frame_array_free(generation:u64)->bool{if FLAGS.load(Acquire)&(1u64<<33)==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}FLAGS.load(Acquire)&2!=0}

pub fn after_frame_backing_free(generation:u64,site:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<34)==0||GENERATION.load(Acquire)!=generation||((flags>>40)&255)!=site as u64{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_codec_private_free(generation:u64)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<35)==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_aac_element_free(generation:u64)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<36)==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_alac_scratch_free(generation:u64,site:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<37)==0||GENERATION.load(Acquire)!=generation||site!=37{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_flac_scratch_free(generation:u64,role:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<38)==0||GENERATION.load(Acquire)!=generation||role!=0{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_wavpack_block_free(generation:u64,lane:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<39)==0||GENERATION.load(Acquire)!=generation||lane!=0{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_wavpack_table_free(generation:u64)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<48)==0||GENERATION.load(Acquire)!=generation{return false;}AFTER.fetch_add(1,AcqRel);BEFORE.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_wavpack_pcm_free(generation:u64)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<49)==0||GENERATION.load(Acquire)!=generation||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_wavpack_controls_free(generation:u64,site:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<50)==0||GENERATION.load(Acquire)!=generation||((flags>>56)&255)!=site as u64||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_wavpack_framepool_free(generation:u64)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<51)==0||GENERATION.load(Acquire)!=generation||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_wavpack_arrays_free(generation:u64,site:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<52)==0||GENERATION.load(Acquire)!=generation||((flags>>56)&255)!=u64::from(site)||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_flac_framepool_free(generation:u64)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<53)==0||GENERATION.load(Acquire)!=generation||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

fn after_flac_owned_free(generation:u64,site:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<54)==0||GENERATION.load(Acquire)!=generation||((flags>>56)&255)!=u64::from(site)||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}
pub fn after_flac_pcm_free(generation:u64,site:u32)->bool{after_flac_owned_free(generation,site)}
pub fn after_flac_controls_free(generation:u64,site:u32)->bool{after_flac_owned_free(generation,site)}

fn after_mov_owned_free(generation:u64,site:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<53)==0||GENERATION.load(Acquire)!=generation||((flags>>56)&255)!=u64::from(site)||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}
pub fn after_mov_framepool_free(generation:u64)->bool{after_mov_owned_free(generation,80)}
pub fn after_mov_pcm_free(generation:u64,site:u32)->bool{after_mov_owned_free(generation,site)}
pub fn after_mov_controls_free(generation:u64,site:u32)->bool{after_mov_owned_free(generation,site)}

pub fn after_stream_objects_free(generation:u64,site:u32)->bool{let flags=FLAGS.load(Acquire);if flags&(1u64<<55)==0||GENERATION.load(Acquire)!=generation||((flags>>56)&255)!=u64::from(site)||BEFORE.compare_exchange(0,1,AcqRel,Acquire).is_err(){return false;}AFTER.fetch_add(1,AcqRel);if unsafe{SetEvent(ENTERED.load(Acquire)as usize as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(Acquire)as usize as *mut _,u32::MAX)}!=0{ERROR.store(1,Release);return true;}flags&2!=0}

pub fn after_demux_tables_free(generation:u64,site:u32)->bool{after_stream_objects_free(generation,site)}

// Private format-object selectors104/105 reuse existing bounded event storage.
pub fn after_format_packets_free(generation:u64,site:u32)->bool{after_stream_objects_free(generation,site+103)}
