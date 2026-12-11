// GPL-3.0-only. Maximum retained R/P ownership and original-thread stack probe.
use super::*;

fn source_key(config: Config, view: &PreparationView) -> DspKey {
    let mut key = view.key().clone();
    let b = resource_key(config, 2, key.dsp_revision.get());
    key.identity = b.identity;
    key.source = b.source;
    key.metadata_revision = b.metadata_revision;
    key.header_policy = b.header_policy;
    key
}
fn entry(graph: &mut Graph, index: usize) -> Result<SourceProfileEntry> {
    let view = graph.views[index].as_ref().unwrap();
    let key = source_key(graph.config, view);
    let compiled = compiled(
        &mut graph.compiler,
        graph.config,
        &key,
        view.key().dsp_revision.get(),
        0.0,
    )?;
    let ready = ready(&key, &compiled, vec![view.key().clone()]);
    let selection = GainSelection {
        requested_mode: ReplayGainMode::Disabled,
        availability: GainAvailability::Disabled,
        target: TargetLoudness::default(),
        selected: None,
        preamp_branch: PreampBranch::WithoutGain,
        preamp_db: PreampDb::new(0.0).unwrap(),
        requested_db: 0.0,
        diagnostics: BoundedVec::new(vec![]).unwrap(),
    };
    SourceProfileEntry::prepare(view, key, selection, ready, &compiled)
}
fn packet(graph: &mut Graph, basis: SourceBasis, serial: u64) -> Result<Box<SourceExchangePacket>> {
    let permit = graph.port.reserve_source_exchange()?;
    let mut entries = [const { None }; 3];
    for (index, slot) in entries.iter_mut().enumerate() {
        *slot = Some(entry(graph, index)?);
    }
    let mut pairs = [const { None }; 3];
    let mut next = 0;
    for i in 0..3 {
        for j in i + 1..3 {
            let av = graph.views[i].as_ref().unwrap();
            let bv = graph.views[j].as_ref().unwrap();
            let a = compiled(
                &mut graph.compiler,
                graph.config,
                &source_key(graph.config, av),
                av.key().dsp_revision.get(),
                0.0,
            )?;
            let b = compiled(
                &mut graph.compiler,
                graph.config,
                &source_key(graph.config, bv),
                bv.key().dsp_revision.get(),
                0.0,
            )?;
            pairs[next] = Some(SourcePairEntry::prepare(
                entries[i].as_ref().unwrap(),
                &a,
                entries[j].as_ref().unwrap(),
                &b,
            )?);
            next += 1;
        }
    }
    SourceExchangePacket::prepare(
        permit,
        SourceExchangeRequest {
            token: OperationToken::new(100 + serial).unwrap(),
            job: CompileJobId::new(serial).unwrap(),
            serial: SourceBindingSerial::new(serial).unwrap(),
        },
        basis,
        entries,
        pairs,
    )
}
struct Held {
    graph: Box<Graph>,
    pending: Box<SourceExchangePacket>,
    entry_stack: StackSample,
    end_stack: StackSample,
}
#[inline(never)]
fn build_max(config: Config) -> Result<Held> {
    let entry_stack = stack_raw();
    let mut graph = Graph::new(config)?;
    let old = prepared_resource(&mut graph.compiler, config, 1)?;
    graph.submit(old, 0)?;
    let history = (config.rate as usize * 32 / 1000).min(4096);
    for _ in 0..history.div_ceil(config.frames) + 2 {
        graph.service(1, config.frames)?;
        graph.drain();
    }
    let next = prepared_resource(&mut graph.compiler, config, 2)?;
    graph.submit(next, 1)?;
    let mut found = false;
    for _ in 0..256 {
        graph.service(1, config.frames)?;
        graph.drain();
        let facade = graph.renderer.dsp().unwrap();
        if facade.topology_progress().0.phase == TopologyPhase::Fade && facade.topology.offset > 0 {
            found = true;
            break;
        }
    }
    if !found {
        return Err(Error::HandoffNotReady);
    }
    let latest = prepared_resource(&mut graph.compiler, config, 3)?;
    graph.submit(latest, 2)?;
    let basis = source_runtime_basis(&mut graph.renderer, &mut graph.port);
    let first = packet(&mut graph, basis, 1)?;
    graph
        .port
        .submit_source_exchange(first)
        .map_err(|_| Error::Busy)?;
    graph.service(2, config.frames)?;
    graph.drain();
    let basis = source_runtime_basis(&mut graph.renderer, &mut graph.port);
    let pending = packet(&mut graph, basis, 2)?;
    assert_eq!(graph.port.preparation_owners(), 3);
    assert_eq!(graph.compiler.stats().entries, 96);
    // The active source packet and this exact pending build exhaust the quota.
    assert!(matches!(
        graph.port.reserve_source_exchange(),
        Err(Error::Busy)
    ));
    let graph = Box::new(graph);
    let end_stack = stack_raw();
    Ok(Held {
        graph,
        pending,
        entry_stack,
        end_stack,
    })
}
#[inline(never)]
fn render_only(mut held: Held) -> Value {
    let stack_entry = stack_raw();
    let graph = &mut held.graph;
    let first = graph.port.take_source_exchange_reply().unwrap();
    assert!(matches!(first.kind(), SourceReplyKind::Committed { .. }));
    drop(first);
    graph
        .port
        .submit_source_exchange(held.pending)
        .unwrap_or_else(|_| panic!("pending packet"));
    graph.output_command(2, 0.25).unwrap();
    let started = Instant::now();
    let first_ns = graph.service(2, graph.config.frames).unwrap();
    let after_binding = stack_raw();
    let mut service_times = Vec::with_capacity(128);
    let mut error = None;
    for _ in 0..128 {
        graph.drain();
        while let Some(reply) = graph.port.take_source_exchange_reply() {
            drop(reply);
        }
        match graph.service(2, graph.config.frames) {
            Ok(ns) => service_times.push(ns),
            Err(e) => {
                error = Some(format!("{e:?}"));
                break;
            }
        }
    }
    let end_stack = stack_raw();
    json!({"first_source_binding_service_ns":first_ns,"services":summary(&mut service_times),"error":error,
        "component_wall_ns":started.elapsed().as_nanos() as u64,"stack_entry":stack_entry.value(),"stack_after_source_binding":after_binding.value(),"stack_after_service":end_stack.value(),
        "heap":"Existing alloc/realloc/dealloc guard passed on every actual service"})
}
fn memory_case(config: Config) -> Value {
    let before = crate::performance_support::observation().0;
    let (result, calls, requested) = crate::performance_support::allocations(|| build_max(config));
    let held = match result {
        Ok(h) => h,
        Err(e) => {
            return json!({"config":format!("{config:?}"),"refused":format!("{e:?}"),"allocation_calls":calls,"requested_bytes":requested});
        }
    };
    let held_process = crate::performance_support::observation().0;
    let facade = held.graph.renderer.dsp().unwrap().charged_bytes();
    let transport = held.graph.renderer.limits.prepared_bytes;
    let compiler = crate::application::EQ_COMPILER_WORK_BYTES;
    let cache = held.graph.compiler.stats();
    let before_stack = held.entry_stack.value();
    let after_stack = held.end_stack.value();
    let render = std::thread::Builder::new()
        .name("R-render-stack-owned".into())
        .stack_size(2 * 1024 * 1024)
        .spawn(move || render_only(held))
        .unwrap()
        .join()
        .unwrap();
    let after = crate::performance_support::observation().0;
    json!({"config":format!("{config:?}"),"allocation_calls":calls,"cumulative_requested_bytes":requested,
        "requested_byte_meaning":"Cumulative successful-or-attempted allocation/reallocation request bytes for this exact graph construction; conservative upper bound on its retained Rust heap, includes transients and probe wrapper, excludes allocator overhead/native stacks/framework",
        "facade_charge_bytes":facade,"transport_prepared_charge_bytes":transport,"I_compiler_fixed_charge_bytes":compiler,
        "R_source_runtime_reservation_bytes":transition::SourceRuntime::RESERVATION_BYTES,
        "R_source_runtime_layout_bytes":std::mem::size_of::<transition::SourceRuntime>(),
        "R_initial_setup_context_layout_bytes":std::mem::size_of::<InitialDspSetup>(),
        "R_prepared_layout_bytes":std::mem::size_of::<Prepared>(),
        "I_context_layout_bytes":std::mem::size_of::<crate::application::EqCompileContext>(),
        "shared_payload_qualification":"Fixed shared-reference/context and declared compiler charges included; actual I raw capture/profile/UI payloads and allocator/native framework overhead remain external, not manufactured by this graph fixture",
        "aggregate_declared_charge_bytes":facade+transport+compiler,"requested_upper_bound_within_declared_charge":requested<=(facade+transport+compiler) as u64,
        "probe_graph_wrapper_bytes":std::mem::size_of::<Graph>(),"unique_certificates":cache.entries,"cache_bytes":cache.bytes,"cache_hits":cache.hits,
        "prepared_owners":3,"running_banks":2,"pending_descriptor":1,"source_packets":2,"max_object_key_bytes":MAX_OBJECT_KEY_BYTES,
        "compiler_setup_stack_entry":before_stack,"compiler_setup_stack_after":after_stack,"render_only":render,
        "process_before":before,"process_max_graph_held":held_process,"process_after_graph_and_render_owner_retired":after})
}
pub(super) fn measure(smoke: bool) -> Vec<Value> {
    let mut results = Vec::new();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        let config = Config {
            rate: 384000,
            mask: 0x63f,
            precision,
            frames: 256,
            slow: false,
            integer: false,
            encoding: pcm::Encoding::Float64,
        };
        // The compiler/setup and render-only workers are separate original,
        // explicitly2MiB-stack owners and both are joined before final output.
        let result = std::thread::Builder::new()
            .name("R-compiler-stack-owned".into())
            .stack_size(2 * 1024 * 1024)
            .spawn(move || memory_case(config))
            .unwrap()
            .join()
            .unwrap();
        results.push(result);
        if smoke {
            break;
        }
    }
    results
}
