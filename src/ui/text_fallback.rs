// GPL-3.0-only. Extend Windows' single-family Han fallback without replacing UI fonts.
pub(crate) fn install(window: &slint::Window) {
    #[cfg(windows)]
    {
        use i_slint_core::{textlayout::sharedparley::fontique, window::WindowInner};
        let context = WindowInner::from_pub(window).context().font_context();
        let mut context = context.borrow_mut();
        let collection = &mut context.collection;
        let han = fontique::Script::from_bytes(*b"Hani");
        // Fontique's DirectWrite adapter selects one family from a script sample.
        // Windows can select Yu Gothic UI, which
        // covers the sample but lacks Simplified Chinese titles such as 爱丽丝.
        // Retain the system/user Han chain first, then try installed Chinese families.
        // Fontique also appends Han fallbacks to every script query, so these
        // families can supply missing glyphs outside Han. Unchanged shaping is
        // verified only for the regression samples, not all scripts or text.
        // Coverage depends on installed fonts; no font files are bundled or copied.
        // This change makes no measured resource-use claim.
        let mut families: Vec<_> = collection.fallback_families(han).collect();
        for name in [
            "Microsoft YaHei UI",
            "Microsoft YaHei",
            "Microsoft JhengHei UI",
            "Microsoft JhengHei",
            "SimSun",
            "MingLiU",
        ] {
            if let Some(family) = collection.family_id(name)
                && !families.contains(&family)
            {
                families.push(family);
            }
        }
        collection.set_fallbacks(han, families.into_iter());
    }
    #[cfg(not(windows))]
    let _ = window;
}
