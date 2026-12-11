// Test-only exact pre-change constructor body.
// Source: src/application/collection_router.rs SHA256 0f232d4666f57aad97e4a6f4523a9abb6e02e84abe78fad687e2cdb893f94bce.
fn legacy_mailbox() -> Mailbox {
    Mailbox {
        inbox: VecDeque::with_capacity(CLIENTS),

        completed: VecDeque::with_capacity(CLIENTS + 1),

        waiting: None,

        busy: [false; CLIENTS],

        last_local: [0; CLIENTS],

        budget: PageBudget::new(),

        artwork: None,

        field_document_gate: FieldDocumentGate::default(),

        pending_field_save: None,

        field_save_sequence: 0,

        draining: false,

        prefer_frontend: false,

        allow_queue: false,

        grant: None,

        acknowledgments: VecDeque::with_capacity(32),

        last_ack: None,

        lost_acknowledgments: 0,

        controls: VecDeque::with_capacity(1),

        control_busy: false,

        control_last: 0,

        receipts: Some(Default::default()),

        continuation_wake: None,

        publication_edge: false,

        #[cfg(test)]
        switch_inspect_hold: None,
    }
}
