//! Footer replacement keeps the existing layout and the focused editor's cursor together.

use super::*;
use crate::app_event::AppEvent;
use crate::app_event_sender::AppEventSender;
use crate::bottom_pane::ChatComposer;
use crate::bottom_pane::footer::inset_footer_hint_area;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::unbounded_channel;

fn composer() -> ChatComposer {
    let (tx, _rx) = unbounded_channel::<AppEvent>();
    let mut composer = ChatComposer::new(
        /*has_input_focus*/ true,
        AppEventSender::new(tx),
        /*enhanced_keys_supported*/ false,
        "Ask Codex".to_string(),
        /*disable_paste_burst*/ true,
    );
    composer.set_status_line_enabled(/*enabled*/ true);
    composer.set_status_line(Some(Line::from("MODEL STATUS").into()));
    composer
}

fn render(
    composer: &ChatComposer,
    footer: Option<&TranscriptFooter>,
) -> (Buffer, Option<(u16, u16)>) {
    let options = composer.resolve_render_options(ComposerRenderOptions {
        footer,
        separate_status_line: true,
        ..ComposerRenderOptions::default()
    });
    let width = 60;
    let area = Rect::new(
        /*x*/ 0,
        /*y*/ 0,
        width,
        composer.desired_height_with_options(width, options),
    );
    let mut buffer = Buffer::empty(area);
    composer.render_with_options(area, &mut buffer, /*mask_char*/ None, options);
    (buffer, composer.cursor_pos_with_options(area, options))
}

fn text(buffer: &Buffer) -> String {
    buffer
        .content
        .chunks(usize::from(buffer.area.width))
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn ambient_pet_footer_width_keeps_status_input_and_cursor_aligned() {
    let mut composer = composer();
    composer.set_text_content("hello".into(), Vec::new(), Vec::new());
    composer.set_status_line(Some(Line::from("s".repeat(70)).into()));
    // Keep the focus state supplied by the actual Find footer; vary only its layout inputs.
    let find_footer = |text, cursor_column| {
        let mut transcript = crate::transcript_view::TranscriptView::default();
        transcript.begin_search();
        let mut footer = transcript
            .footer_with_navigation(80, crate::motion::MotionMode::Reduced, "")
            .expect("active Find footer");
        footer.text = text;
        footer.cursor_column = Some(cursor_column);
        footer
    };
    let footer = find_footer(
        Line::from("Find: ".to_string() + &"needle".repeat(12)).into(),
        72,
    );
    let options = composer.resolve_render_options(ComposerRenderOptions {
        footer: Some(&footer),
        textarea_right_reserve: 11,
        surface_right_reserve: 9,
        full_width_footer: true,
        minimum_height: 6,
        separate_status_line: true,
        ..ComposerRenderOptions::default()
    });
    let area = Rect::new(3, 8, 80, composer.desired_height_with_options(80, options));
    let layout = composer.layout_with_options(area, options);
    assert_eq!(layout.footer.width, 80);
    assert_eq!(layout.composer.width, 69);
    assert_eq!(layout.status.x, 5);
    assert_eq!(layout.status.width, 67);
    let hint_area = inset_footer_hint_area(layout.footer);
    assert_eq!(
        composer.cursor_pos_with_options(area, options),
        Some((hint_area.x + 72, hint_area.y))
    );

    let multiline_footer = find_footer(
        vec![Line::from("Find: needle"), Line::from("Enter next")].into(),
        8,
    );
    let multiline_options = ComposerRenderOptions {
        footer: Some(&multiline_footer),
        ..options
    };
    assert_eq!(
        composer
            .layout_with_options(area, multiline_options)
            .footer
            .width,
        69
    );

    let status_only_options = ComposerRenderOptions {
        footer: None,
        ..options
    };
    // Without room for the reserved hint row, the status line is the clear final row.
    let tight_area = Rect { height: 4, ..area };
    let status = composer
        .layout_with_options(tight_area, status_only_options)
        .status;
    assert_eq!(
        (status.width, status.height, status.bottom()),
        (78, 1, tight_area.bottom())
    );
    // The reserved hint row takes the final row, so the status line above it stays protected.
    let status = composer
        .layout_with_options(area, status_only_options)
        .status;
    assert_eq!(
        (status.width, status.height, status.bottom()),
        (67, 2, area.bottom() - 1)
    );
    let overlapping_options = ComposerRenderOptions {
        footer_image_rows: Some((status.y, status.bottom())),
        ..status_only_options
    };
    let status = composer
        .layout_with_options(area, overlapping_options)
        .status;
    assert_eq!((status.width, status.height), (67, 2));
    composer.set_status_line(Some(Line::from("s".repeat(90)).into()));
    let status = composer
        .layout_with_options(area, status_only_options)
        .status;
    assert_eq!((status.width, status.height), (67, 2));
}

#[test]
fn retained_command_suggestions_yield_paint_and_cursor_to_find() {
    let mut composer = composer();
    composer.draft.textarea.insert_str("/");
    composer.sync_popups();
    let original = render(&composer, /*footer*/ None);
    let footer = TranscriptFooter {
        text: vec![
            Line::from("Find: needle"),
            Line::from("Enter next · Esc close"),
        ]
        .into(),
        cursor_column: Some(8),
        is_interactive: true,
    };
    let options = composer.resolve_render_options(ComposerRenderOptions {
        footer: Some(&footer),
        command_popup_placement: CommandPopupPlacement::Hidden,
        separate_status_line: true,
        ..ComposerRenderOptions::default()
    });
    let mut frames = Vec::new();
    for (width, height) in [(60, 8), (24, 8), (12, 3)] {
        let area = Rect::new(/*x*/ 0, /*y*/ 0, width, height);
        let mut buffer = Buffer::empty(area);
        composer.render_with_options(area, &mut buffer, /*mask_char*/ None, options);
        let cursor = composer.cursor_pos_with_options(area, options);
        let footer_area =
            inset_footer_hint_area(composer.layout_with_options(area, options).footer);
        assert_eq!(
            cursor,
            (footer_area.width > 8 && footer_area.height > 0)
                .then_some((footer_area.x + 8, footer_area.y))
        );
        assert!(matches!(composer.popups.active, ActivePopup::Command(_)));
        assert_eq!(composer.draft.textarea.text(), "/");
        frames.push(format!(
            "{width}x{height}, cursor {cursor:?}\n{}",
            text(&buffer)
        ));
    }
    insta::assert_snapshot!(
        "find_hides_retained_command_suggestions",
        frames.join("\n\n")
    );
    assert_eq!(render(&composer, /*footer*/ None), original);
}

#[test]
fn copying_from_find_preserves_the_query_above_selection_feedback() {
    let mut composer = composer();
    let footer = TranscriptFooter {
        text: vec![
            Line::from("Find: needle"),
            Line::from("Ctrl+C copy · Esc clear selection"),
        ]
        .into(),
        cursor_column: None,
        is_interactive: true,
    };
    composer.show_footer_flash(
        "Copied selection to clipboard".into(),
        Duration::from_secs(/*secs*/ 3),
    );
    let (buffer, cursor) = render(&composer, Some(&footer));
    assert_eq!(cursor, None);
    let output = text(&buffer);
    assert!(output.contains("Find: needle"));
    assert!(output.contains("Copied selection to clipboard"));
    insta::assert_snapshot!("transcript_find_copy_footer", output);
}

#[test]
fn interactive_query_keeps_focus_over_underlying_hints_but_empty_override_wins() {
    let mut composer = composer();
    let footer = TranscriptFooter {
        text: vec![
            Line::from("Find: needle"),
            Line::from("Enter next · Esc close"),
        ]
        .into(),
        cursor_column: Some(12),
        is_interactive: true,
    };
    let expected = render(&composer, Some(&footer));
    composer.set_footer_hint_override(Some(vec![("ctrl+c".to_string(), "quit".to_string())]));
    assert_eq!(render(&composer, Some(&footer)), expected);
    composer.set_footer_hint_override(Some(Vec::new()));
    assert_eq!(
        render(&composer, Some(&footer)),
        render(&composer, /*footer*/ None)
    );
}
