//! UI preferences projection and queue-only persistence sampling.
use super::MainWindow;
use kouphonic::application::Application;
use kouphonic::library_fields::{FieldId, SearchFields};
use slint::{ComponentHandle, Model, ModelRc};
use std::{cell::Cell, rc::Rc};

pub(super) fn search_fields(view: &MainWindow) -> SearchFields {
    view.get_search_field_ids()
        .iter()
        .filter_map(|id| id.parse().ok().and_then(|value| FieldId::new(value).ok()))
        .collect::<Vec<_>>()
        .try_into()
        .unwrap_or_default()
}

pub(super) fn project_search_fields(view: &MainWindow, fields: SearchFields) {
    let ids = fields.ids().map(|id| id.get().to_string().into()).collect::<Vec<_>>();
    view.set_search_field_ids(ModelRc::from(Rc::new(slint::VecModel::from(ids))));
}

fn saved_ratio(value: f32) -> f64 {
    (f64::from(value) * 1e6).round() / 1e6
}

pub(super) fn read_presentation(view: &MainWindow) -> kouphonic::settings::PresentationSettings {
    use kouphonic::settings::{ColorTheme, FontSettings, PresentationSettings, WorkspaceSettings};
    PresentationSettings {
        color_theme: ColorTheme::from_index(view.get_color_theme_index()),
        search_fields: search_fields(view),
        artwork: kouphonic::settings::ArtworkPreferences {
            maximum_edge: view.get_artwork_card_edge().clamp(128, 1024) as u16,
        },
        thumbnails: kouphonic::metadata::artwork::disk_cache::Preferences {
            enabled:view.get_thumbnail_cache_enabled(), maximum_edge:view.get_thumbnail_cache_edge().clamp(32,256) as u16,
        },
        sidebar_expanded: view.get_rail_expanded(),
        close_behavior: if view.get_close_to_tray() { kouphonic::settings::WindowCloseBehavior::Tray } else { kouphonic::settings::WindowCloseBehavior::Exit },
        fonts: FontSettings {
            large: view.get_large_font_size() as u16,
            regular: view.get_legacy_regular_font_size() as u16,
            sidebar: view.get_song_font_size().round() as u16,
            current_lyric: view.get_current_lyric_size() as u16,
            other_lyrics: view.get_other_lyrics_size() as u16,
        },
        workspace: WorkspaceSettings {
            landscape_aspect: (view.get_landscape_aspect() as f64 * 1e6).round() / 1e6,
            wide_aspect: (view.get_wide_aspect() as f64 * 1e6).round() / 1e6,
            landscape_width: view.get_landscape_width().round() as u32,
            wide_width: view.get_wide_width().round() as u32,
            ratios: std::array::from_fn(|index| {
                saved_ratio(view.get_layout_ratios().row_data(index).unwrap_or_default())
            }),
            expanded_right_ratio: Some(view.get_expanded_right_ratio())
                .filter(|ratio| *ratio > 0.0)
                .map(saved_ratio),
        },
    }
}
pub(super) fn project_workspace(
    view: &MainWindow,
    settings: kouphonic::settings::WorkspaceSettings,
) {
    view.set_landscape_aspect(settings.landscape_aspect as f32);
    view.set_wide_aspect(settings.wide_aspect as f32);
    view.set_landscape_width(settings.landscape_width as f32);
    view.set_wide_width(settings.wide_width as f32);
    view.set_expanded_right_ratio(settings.expanded_right_ratio.unwrap_or_default() as f32);
    // Retain the bounded model through threshold edits and divider movement.
    // Only changed cuts notify layout; inactive cuts keep their original owner.
    let ratios = view.get_layout_ratios();
    if let Some(model) = ratios.as_any().downcast_ref::<slint::VecModel<f32>>()
        && model.row_count() == settings.ratios.len()
    {
        for (index, value) in settings.ratios.iter().enumerate() {
            let value = *value as f32;
            if model.row_data(index) != Some(value) {
                model.set_row_data(index, value);
            }
        }
    } else {
        view.set_layout_ratios(ModelRc::from(Rc::new(slint::VecModel::from(
            settings.ratios.map(|v| v as f32).to_vec(),
        ))));
    }
}
pub(super) fn project_presentation(
    view: &MainWindow,
    settings: kouphonic::settings::PresentationSettings,
) {
    view.set_color_theme_index(settings.color_theme.index());
    project_search_fields(view, settings.search_fields);
    project_workspace(view, settings.workspace);
    view.set_artwork_card_edge(i32::from(settings.artwork.maximum_edge));
    view.set_thumbnail_cache_enabled(settings.thumbnails.enabled);
    view.set_thumbnail_cache_edge(i32::from(settings.thumbnails.maximum_edge));
    // Existing settings13 documents still carry both fields. The sidebar
    // value controls both uses, and the old regular value survives unrelated saves.
    view.set_legacy_regular_font_size(i32::from(settings.fonts.regular));
    view.set_song_font_size(f32::from(settings.fonts.sidebar));
    view.set_large_font_size(settings.fonts.large as i32);
    view.set_current_lyric_size(settings.fonts.current_lyric as i32);
    view.set_other_lyrics_size(settings.fonts.other_lyrics as i32);
    // Explicit saved state wins over automatic width latching before reveal.
    view.set_rail_choice(i32::from(settings.sidebar_expanded));
    view.set_close_to_tray(settings.close_behavior == kouphonic::settings::WindowCloseBehavior::Tray);
}
pub(super) fn register_preferences(view: &MainWindow) {
    let weak = view.as_weak();
    view.on_color_theme_changed(move || {
        if let Some(view) = weak.upgrade()
            && view.get_ready()
        {
            let theme = kouphonic::settings::ColorTheme::from_index(view.get_color_theme_index());
            kouphonic::window::apply_title_bar_theme(view.window(), theme);
        }
    });
    let weak = view.as_weak();
    view.on_ratio_edited(move |index, value| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if !view.get_ready() || view.get_closing() || view.get_license_open() || view.get_collection_recovery_visible() {
            return;
        }
        let mut settings = read_presentation(&view).workspace;
        // Commit at the same precision as the readback so the next drag keeps other cuts fixed.
        if index >= 0 && settings.set_ratio(index as usize, saved_ratio(value)) {
            project_workspace(&view, settings);
        }
    });
    let weak = view.as_weak();
    view.on_threshold_edited(move |index, text| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if !view.get_ready() || view.get_closing() || view.get_license_open() || view.get_collection_recovery_visible() {
            return;
        }
        let previous = read_presentation(&view).workspace;
        let mut settings = previous;
        let value = text.trim().parse::<f64>().unwrap_or(f64::NAN);
        match index {
            0 => settings.landscape_aspect = value,
            2 => settings.wide_aspect = value,
            1 | 3
                if value.is_finite()
                    && value.fract() == 0.0
                    && (0.0..=u32::MAX as f64).contains(&value) =>
            {
                if index == 1 {
                    settings.landscape_width = value as u32;
                } else {
                    settings.wide_width = value as u32;
                }
            }
            _ => {
                settings.landscape_aspect = f64::NAN;
            }
        }
        match settings.validate() {
            Ok(()) => {
                project_workspace(&view, settings);
                view.set_preference_warning("".into());
                view.invoke_layout_setting_result("".into());
            }
            Err(error) => {
                project_workspace(&view, previous);
                let message: slint::SharedString = error.to_string().into();
                view.set_preference_warning(message.clone());
                view.invoke_layout_setting_result(message);
            }
        }
    });
}

pub(super) fn save_presentation_sample(
    app: &Application,
    view: &MainWindow,
    last: &Cell<kouphonic::settings::WindowGeometry>,
) {
    // A close before settings restoration must preserve the stored geometry,
    // not replace it with the transient startup window.
    if !view.get_ready() || view.get_window_opening() || !view.window().is_visible() {
        return;
    }
    if let Some(geometry) = kouphonic::window::capture(view.window()) {
        last.set(geometry);
    }
    if let Some(speed) = kouphonic::settings::MotionSpeed::from_index(view.get_motion_speed_index())
    {
        app.set_motion_speed(speed);
    }
    app.set_presentation_preferences(read_presentation(view));
    app.set_lyric_preferences(kouphonic::settings::LyricPreferences {
        active_opacity: view.get_lyric_active_opacity() as u8,
        inactive_opacity: view.get_lyric_inactive_opacity() as u8,
        follow_inactivity_seconds: view.get_lyric_follow_seconds() as u8,
    });
    app.set_presentation(
        last.get(),
        [
            view.get_title_pixels(),
            view.get_artist_pixels(),
            view.get_album_pixels(),
            view.get_date_pixels(),
        ]
        .map(|v| v.round().clamp(48.0, 2000.0) as u16),
    );
}

// Native saved outer geometry uses Windows DPI. A supported Slint app-scale
// override can differ, so restore must not leave a client below its UI minimum.
pub(super) fn ensure_usable_client_size(view: &MainWindow) {
    let current = view.window().size();
    let scale = view.window().scale_factor();
    let width = current.width as f32 / scale;
    let height = current.height as f32 / scale;
    let minimum_width = view.get_minimum_client_width();
    let minimum_height = view.get_minimum_client_height();
    // Native physical rounding may land less than one pixel below the minimum.
    // Avoid sending the same rounded resize on every UI poll.
    let tolerance = 1.0 / scale;
    if width + tolerance < minimum_width || height + tolerance < minimum_height {
        // Explicit physical units also work when Winit's OS scale differs
        // from Slint's app-scale override; Winit LogicalSize uses OS DPI.
        view.window().set_size(slint::PhysicalSize::new(
            (width.max(minimum_width) * scale).ceil() as u32,
            (height.max(minimum_height) * scale).ceil() as u32,
        ));
    }
}
