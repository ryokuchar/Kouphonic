//! Product regression for all-or-nothing borrowed model admission.
use super::*;
use kouphonic::page::PageBudget;

#[test]
fn ui_publication_rejection_retains_rows_identity_viewport_and_count() {
    let _view = tests::isolated_component();
    let budget = PageBudget::new();
    let make_page = |generation, title| {
        let mut builder = budget.reserve().unwrap();
        builder
            .push_projection(
                TrackId::new(generation as i64).unwrap(),
                title,
                "Artist",
                "Album",
            )
            .unwrap();
        builder.finish(PageStamp {
            query_generation: generation,
            db_generation: 1,
        })
    };
    let original = make_page(7, "Original");
    let replacement = make_page(8, "Replacement");
    let model = ContinuousModel::new();
    model
        .update(
            1,
            original.stamp(),
            std::slice::from_ref(&original),
            [0, 128],
        )
        .unwrap();
    let retained = model.pages.borrow()[0].1.clone();
    let old_identity = model.identity(0);
    let error = model.update(
        999,
        replacement.stamp(),
        std::slice::from_ref(&replacement),
        [0, u64::MAX],
    );
    assert_eq!(
        error,
        Err("Viewport offset exceeds the display index limit.")
    );
    assert_eq!(model.row_count(), 1);
    assert_eq!(model.stamp.get(), original.stamp());
    assert_eq!(model.viewport.get(), [0, 128]);
    assert_eq!(model.identity(0), old_identity);
    assert_eq!(model.row_data(0).unwrap().title, "Original");
    assert!(Rc::ptr_eq(&retained, &model.pages.borrow()[0].1));
    model
        .update(
            2,
            replacement.stamp(),
            std::slice::from_ref(&replacement),
            [0, 128],
        )
        .unwrap();
    assert_eq!(model.row_count(), 2);
    assert_eq!(model.row_data(0).unwrap().title, "Replacement");
    assert_eq!(model.identity(0).unwrap().1, replacement.stamp());
    assert_eq!(model.pages.borrow().len(), 1);
}
