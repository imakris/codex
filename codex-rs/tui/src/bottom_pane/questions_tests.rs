//! Question orchestration retains input buffers and renders pending-question summaries.
use super::*;
use codex_protocol::items::AsyncUserInputQuestion;
use crossterm::event::KeyModifiers;
use itertools::Itertools as _;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::unbounded_channel;

fn selectable_question_pane(title: &str, options: Option<Vec<String>>) -> BottomPane {
    let (tx, _rx) = unbounded_channel();
    let mut pane = super::tests::test_pane(AppEventSender::new(tx));
    pane.push_async_questions(
        "message",
        &[codex_protocol::items::AsyncUserInputQuestion {
            title: title.into(),
            options,
        }],
    );
    pane.questions.as_mut().unwrap().set_expanded(true);
    pane
}

fn render_question(pane: &BottomPane, area: Rect) -> Buffer {
    let mut buffer = Buffer::empty(area);
    pane.render(area, &mut buffer);
    buffer
}

fn question_text_start(buffer: &Buffer, text: &str) -> (u16, u16) {
    let area = buffer.area;
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let suffix = (x..area.right())
                .map(|column| buffer[(column, y)].symbol())
                .collect::<String>();
            if suffix.starts_with(text) {
                return (x, y);
            }
        }
    }
    panic!("question text {text:?} not visible");
}

fn select_question_text(
    pane: &mut BottomPane,
    buffer: &Buffer,
    start: (u16, u16),
    end: (u16, u16),
) {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::{Down, Drag, Up};
    for (kind, (column, row)) in [(Down(Left), start), (Drag(Left), end), (Up(Left), end)] {
        let event = crossterm::event::MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(pane.prepare_composer_mouse(event));
        let rendered = render_question(pane, buffer.area);
        assert!(
            pane.handle_composer_mouse(event),
            "unhandled {event:?} in {rendered:?}"
        );
    }
}

fn copy_question_text(
    pane: &mut BottomPane,
    status: crate::clipboard_copy::CopyStatus,
) -> Option<String> {
    let mut copied = None;
    pane.copy_composer_selection(
        &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
        |text| {
            copied = Some(text.to_string());
            Ok(status)
        },
    );
    copied
}

#[test]
fn expanded_question_selection_preserves_unicode_source_after_resize() {
    let title = "Route 👨‍👩‍👧‍👦  café 界\n👩🏽‍💻 along the river?";
    let mut pane = selectable_question_pane(title, None);
    let buffer = render_question(&pane, Rect::new(7, 4, 28, 18));
    let start = question_text_start(&buffer, "Route");
    let last = question_text_start(&buffer, "?");
    select_question_text(&mut pane, &buffer, (last.0 + 1, last.1), start);
    render_question(&pane, Rect::new(2, 1, 45, 18));
    assert_eq!(
        copy_question_text(&mut pane, crate::clipboard_copy::CopyStatus::Confirmed).as_deref(),
        Some(title)
    );
    assert!(pane.questions.as_ref().unwrap().submission.is_none());
}

#[test]
fn expanded_question_option_copy_omits_markers_and_soft_wraps() {
    let label = "Scenic 👨‍👩‍👧‍👦 route through café gardens!";
    let mut pane = selectable_question_pane("Choose a route?", Some(vec![label.into()]));
    let buffer = render_question(&pane, Rect::new(3, 2, 29, 18));
    let start = question_text_start(&buffer, "Scenic");
    let last = question_text_start(&buffer, "!");
    select_question_text(&mut pane, &buffer, start, (last.0 + 1, last.1));
    assert_eq!(
        copy_question_text(&mut pane, crate::clipboard_copy::CopyStatus::Confirmed).as_deref(),
        Some(label)
    );
    pane.handle_key_event(KeyCode::Enter.into());
    let submission = pane
        .questions
        .as_ref()
        .and_then(|questions| questions.submission.as_ref())
        .expect("answer submitted");
    assert!(!submission.queued);
    let replies = crate::async_question_reply::parse(&submission.text).expect("question reply");
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].answer, label);
}

#[test]
fn expanded_question_copy_completion_tracks_selection_owner() {
    use crate::clipboard_copy::CopyStatus;
    let mut pane = selectable_question_pane("Question text?", None);
    let buffer = render_question(&pane, Rect::new(0, 0, 50, 12));
    let start = question_text_start(&buffer, "Question");
    select_question_text(&mut pane, &buffer, start, (start.0 + 8, start.1));
    assert_eq!(
        copy_question_text(&mut pane, CopyStatus::Pending(11)).as_deref(),
        Some("Question")
    );
    assert_eq!(
        pane.finish_composer_copy(&(11, Ok(CopyStatus::Unconfirmed)), true),
        Some(8)
    );
    assert_eq!(
        copy_question_text(&mut pane, CopyStatus::Pending(12)).as_deref(),
        Some("Question")
    );
    assert_eq!(
        pane.finish_composer_copy(&(12, Ok(CopyStatus::Confirmed)), true),
        Some(8)
    );
    assert_eq!(copy_question_text(&mut pane, CopyStatus::Confirmed), None);

    select_question_text(&mut pane, &buffer, start, (start.0 + 8, start.1));
    copy_question_text(&mut pane, CopyStatus::Pending(13));
    pane.questions.as_mut().unwrap().set_expanded(false);
    assert_eq!(
        pane.finish_composer_copy(&(13, Ok(CopyStatus::Confirmed)), true),
        None
    );
    pane.questions.as_mut().unwrap().set_expanded(true);
    render_question(&pane, Rect::new(0, 0, 50, 12));
    assert_eq!(copy_question_text(&mut pane, CopyStatus::Confirmed), None);
}

#[test]
fn expanded_question_answer_editor_owns_its_draft_selection() {
    use crate::clipboard_copy::CopyStatus;
    for options in [None, Some(vec!["Named answer".into()])] {
        let mut pane = selectable_question_pane("Question?", options.clone());
        pane.set_composer_text("Main draft".into(), Vec::new(), Vec::new());
        if options.is_some() {
            pane.handle_key_event(KeyCode::Char('2').into());
        }
        pane.handle_paste("Typed answer".into());
        let buffer = render_question(&pane, Rect::new(0, 0, 50, 18));
        let start = question_text_start(&buffer, "Typed");
        select_question_text(&mut pane, &buffer, start, (start.0 + 5, start.1));
        assert_eq!(
            copy_question_text(&mut pane, CopyStatus::Confirmed).as_deref(),
            Some("Typed")
        );
        assert_eq!(
            pane.questions.as_ref().unwrap().composer.current_text(),
            "Typed answer"
        );
        assert_eq!(pane.composer_text(), "Main draft");
        assert!(pane.questions.as_ref().unwrap().submission.is_none());
    }
}

#[test]
fn expanded_question_search_keeps_answer_mouse_ownership() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Up;

    for options in [None, Some(vec!["Named answer".into()])] {
        for vim in [false, true] {
            let mut pane = selectable_question_pane("Question?", options.clone());
            if options.is_some() {
                pane.handle_key_event(KeyCode::Char('2').into());
            }
            pane.handle_paste("Typed answer".into());
            let composer = &mut pane.questions.as_mut().unwrap().composer;
            if vim {
                composer.set_vim_enabled(true);
                composer.handle_key_event(KeyCode::Esc.into());
                composer.handle_key_event(KeyCode::Char('/').into());
            } else {
                composer.handle_key_event(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
            }
            let before = composer.snapshot_draft();
            let area = Rect::new(0, 0, 50, 18);
            let buffer = render_question(&pane, area);
            let (column, row) = question_text_start(&buffer, "Typed");
            for kind in [Down(Left), Up(Left), Down(Left), Up(Left)] {
                let event = crossterm::event::MouseEvent {
                    kind,
                    column,
                    row,
                    modifiers: KeyModifiers::NONE,
                };
                assert!(
                    !pane
                        .questions
                        .as_mut()
                        .unwrap()
                        .composer
                        .prepare_mouse(event)
                );
                pane.prepare_composer_mouse(event);
                render_question(&pane, area);
                assert!(!pane.handle_composer_mouse(event));
            }
            assert_eq!(
                pane.questions.as_ref().unwrap().composer.snapshot_draft(),
                before
            );
            assert_eq!(
                copy_question_text(&mut pane, crate::clipboard_copy::CopyStatus::Confirmed),
                None
            );

            let start = question_text_start(&buffer, "Question");
            select_question_text(&mut pane, &buffer, start, (start.0 + 8, start.1));
            assert_eq!(
                copy_question_text(&mut pane, crate::clipboard_copy::CopyStatus::Confirmed)
                    .as_deref(),
                Some("Question")
            );
            assert_eq!(
                pane.questions.as_ref().unwrap().composer.snapshot_draft(),
                before
            );
        }
    }
}

#[test]
fn expanded_question_click_units_and_copy_failure_keep_source_selection() {
    use crate::clipboard_copy::CopyStatus;
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::{Down, Up};
    let mut pane = selectable_question_pane("Question text?", None);
    let buffer = render_question(&pane, Rect::new(0, 0, 50, 12));
    let (column, row) = question_text_start(&buffer, "Question");
    for clicks in 1..=3 {
        for kind in [Down(Left), Up(Left)] {
            let event = crossterm::event::MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            assert!(pane.prepare_composer_mouse(event));
            let rendered = render_question(&pane, buffer.area);
            assert!(
                pane.handle_composer_mouse(event),
                "click {clicks}, unhandled {event:?} in {rendered:?}"
            );
        }
        if clicks == 1 {
            continue;
        }
        let expected = if clicks == 2 {
            "Question"
        } else {
            "Question text?"
        };
        assert_eq!(
            copy_question_text(&mut pane, CopyStatus::Unconfirmed).as_deref(),
            Some(expected)
        );
        let result = pane.copy_composer_selection(
            &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
            |text| {
                assert_eq!(text, expected);
                Err("clipboard unavailable".into())
            },
        );
        assert_eq!(
            result,
            Some((
                expected.chars().count(),
                Err("clipboard unavailable".into())
            ))
        );
    }
    pane.handle_key_event(KeyCode::Esc.into());
    assert!(pane.questions.as_ref().unwrap().expanded);
    assert_eq!(copy_question_text(&mut pane, CopyStatus::Confirmed), None);
}

#[test]
fn expanded_question_clipped_selection_does_not_authorize_hidden_options() {
    let mut pane = selectable_question_pane(
        "Question?",
        Some(vec![
            "Scenic route through the mountains past the distant hidden destination!".into(),
        ]),
    );
    let buffer = render_question(&pane, Rect::new(0, 0, 22, 8));
    let start = question_text_start(&buffer, "Scenic");
    select_question_text(&mut pane, &buffer, start, (22, 8));
    let copied =
        copy_question_text(&mut pane, crate::clipboard_copy::CopyStatus::Confirmed).unwrap();
    assert!(copied.starts_with("Scenic"));
    assert!(!copied.contains("hidden destination"));
    pane.handle_key_event(KeyCode::Enter.into());
    assert!(pane.questions.as_ref().unwrap().submission.is_none());
}

#[test]
fn expanded_question_prompt_supports_mouse_selection_and_copy() {
    use crate::clipboard_copy::CopyStatus;
    use crate::tui::TuiEvent;
    use crossterm::event::MouseButton;
    use crossterm::event::MouseEvent;
    use crossterm::event::MouseEventKind;
    use ratatui::buffer::Buffer;

    let (tx, _rx) = unbounded_channel();
    let mut pane = super::tests::test_pane(AppEventSender::new(tx));
    pane.push_async_questions(
        "message",
        &[codex_protocol::items::AsyncUserInputQuestion {
            title: "Which route?".into(),
            options: Some(vec!["Scenic route".into(), "Direct route".into()]),
        }],
    );
    pane.questions.as_mut().unwrap().set_expanded(true);
    let area = Rect::new(0, 0, 60, 18);
    let mut buffer = Buffer::empty(area);
    pane.as_renderable().render(area, &mut buffer);
    let row = (0..area.height)
        .find(|&y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .contains("Which route?")
        })
        .expect("visible question prompt");
    let column = (0..area.width)
        .find(|&x| buffer[(x, row)].symbol() == "W")
        .unwrap();
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        let event = MouseEvent {
            kind,
            column: column + u16::from(!matches!(kind, MouseEventKind::Down(_))) * 5,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(pane.prepare_composer_mouse(event));
        assert!(pane.handle_composer_mouse(event));
    }
    let mut copied = None;
    let result = pane.copy_composer_selection(
        &TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
        |text| {
            copied = Some(text.to_string());
            Ok(CopyStatus::Confirmed)
        },
    );
    assert_eq!(copied.as_deref(), Some("Which"));
    assert_eq!(result, Some((5, Ok(CopyStatus::Confirmed))));
    assert!(pane.questions.as_ref().unwrap().submission.is_none());
}

fn preview_pane(questions: &[AsyncUserInputQuestion]) -> BottomPane {
    let (tx, _rx) = unbounded_channel();
    let mut pane = super::tests::test_pane(AppEventSender::new(tx));
    pane.push_async_questions("first", questions);
    pane
}

#[test]
fn questions_flush_buffered_typing_and_record_activity() {
    let mut pane = preview_pane(&[AsyncUserInputQuestion {
        title: "Which way?".into(),
        options: None,
    }]);
    pane.question_editor().set_expanded(/*expanded*/ true);
    pane.handle_paste("pasted ".into());
    assert!(pane.last_composer_activity_at.is_some());
    pane.last_composer_activity_at = None;
    for ch in "answer".chars() {
        pane.handle_key_event(KeyEvent::from(KeyCode::Char(ch)));
    }
    assert!(pane.last_composer_activity_at.is_some());
    std::thread::sleep(paste_burst::PasteBurst::recommended_active_flush_delay());
    assert!(pane.flush_paste_burst_if_due());
    assert_eq!(
        pane.questions.as_ref().unwrap().composer.current_text(),
        "pasted answer"
    );
}

#[test]
fn collapsed_preview_keeps_the_draft_and_separates_queued_messages() {
    let first = format!(
        "**Which** `\x1b[31mrelease\x1b[0m` should we use\nfor [testing](https://example.com/{})?",
        "x".repeat(512),
    );
    let questions = [first.as_str(), "Why?", "When?"].map(|title| AsyncUserInputQuestion {
        title: title.into(),
        options: None,
    });
    let render = |pane: &BottomPane| {
        let area = Rect::new(0, 0, 48, pane.desired_height(/*width*/ 48));
        super::tests::render_snapshot(pane, area)
            .lines()
            .map(str::trim_end)
            .take_while_inclusive(|line| !line.starts_with('›'))
            .join("\n")
    };
    let mut pane = preview_pane(&questions[..1]);
    let single = render(&pane);
    assert!(
        pane.question_summary(ComposerRenderOptions {
            unfocused: true,
            ..Default::default()
        })
        .is_none()
    );
    pane.set_pending_input_preview(vec!["Run the tests".into()], vec![], vec![]);
    pane.handle_paste("Look at ".into());
    pane.attach_images([PathBuf::from("preview.png")]);
    pane.handle_key_event(KeyCode::Left.into());
    let draft = pane.composer.snapshot_draft();
    pane.push_async_questions("more", &questions[1..]);
    let batch_queued = render(&pane);
    assert_eq!(pane.composer.snapshot_draft(), draft);

    let config = toml::from_str("[chat]\nedit_queued_message = ['ctrl-x up']").unwrap();
    pane.set_keymap_bindings(&RuntimeKeymap::from_config(&config).unwrap());
    let editor = pane.question_editor();
    editor.set_expanded(/*expanded*/ true);
    editor.navigate(/*forward*/ true);
    editor.set_expanded(/*expanded*/ false);
    let summary = pane.question_summary(Default::default()).unwrap();
    let narrow = summary.lines(/*width*/ 18, usize::MAX).iter().join("\n");
    assert_eq!(
        summary.lines(/*width*/ 8, /*height*/ 3).iter().join("\n"),
        "2 of 3\nWhy?\n⌃x ↑"
    );
    insta::assert_snapshot!(
        "collapsed_questions_and_queue",
        format!("{single}\n\n{batch_queued}\n\n{narrow}")
    );
}

#[test]
fn collapsed_question_preview_shows_the_last_option_instead_of_a_single_remainder() {
    let choices = ["A", "B", "C", "D"].map(String::from);
    for (count, expected) in [
        (1, "  1. A"),
        (2, "  1. A\n  2. B"),
        (3, "  1. A\n  2. B\n  3. C"),
        (4, "  1. A\n  2. B\n     … 2 more options"),
    ] {
        let pane = preview_pane(&[AsyncUserInputQuestion {
            title: "Which?".into(),
            options: Some(choices[..count].to_vec()),
        }]);
        let summary = pane.question_summary(Default::default()).unwrap();
        let lines = summary.lines(/*width*/ 48, usize::MAX);
        assert_eq!(lines[3..lines.len() - 2].iter().join("\n"), expected);
        for height in 3..lines.len() {
            let clipped = summary.lines(/*width*/ 48, height);
            assert!(clipped.len() <= height);
            assert_eq!(clipped.last().unwrap().to_string(), "⇧← to answer");
            let choices = clipped[2..clipped.len() - 1].iter().join("\n");
            let group = if height >= 3 + count.min(3) {
                expected
            } else {
                ""
            };
            assert_eq!(choices.trim(), group.trim());
        }
    }
}

#[test]
fn collapsed_question_preview_ends_with_a_tinted_answer_hint() {
    let labels = ["Stable", "Beta", "Canary", "Dev", "Nightly"];
    let pane = preview_pane(&[AsyncUserInputQuestion {
        title: "Which release?".into(),
        options: Some(labels.map(String::from).to_vec()),
    }]);
    let summary = pane.question_summary(Default::default()).unwrap();
    insta::assert_snapshot!(
        "collapsed_question_choices",
        summary.lines(/*width*/ 48, usize::MAX).iter().join("\n")
    );
    for (fg, bg) in [
        ((0, 0, 0), (255, 255, 255)),
        ((221, 198, 169), (48, 40, 37)),
    ] {
        crate::terminal_palette::with_test_default_colors(
            crate::terminal_probe::DefaultColors { fg, bg },
            || {
                let gap = ComposerGap::default();
                let bottom = pane.as_renderable_with_options(ComposerRenderOptions {
                    composer_gap: Some(&gap),
                    ..Default::default()
                });
                let area = Rect::new(0, 0, 48, bottom.desired_height(/*width*/ 48));
                let mut buf = ratatui::buffer::Buffer::empty(area);
                bottom.render(area, &mut buf);
                let fill = buf[(2, 2)].bg;
                assert_ne!(fill, ratatui::style::Color::Reset);
                let row = |y| (0..area.width).map(|x| buf[(x, y)].symbol()).join("");
                assert_eq!(row(3).trim(), "Which release?");
                assert_eq!(row(7).trim(), "… 3 more options");
                assert!(row(8).trim().is_empty());
                assert_eq!(row(9).trim_end(), "  ⇧← to answer");
                for y in [1, 8, 9] {
                    assert!((0..area.width).all(|x| buf[(x, y)].bg == fill));
                }
                let hint = crate::footer_hint::shortcut("⇧←", "to answer");
                for (x, span) in [2, 5].into_iter().zip(hint.spans) {
                    let fg = crate::style::readable_color_on(span.style.fg.unwrap(), Some(fill));
                    assert_eq!(buf[(x, 9)].fg, fg);
                }
                assert_eq!(buf[(0, 10)].bg, crate::style::user_message_bg(bg));
                assert_ne!(buf[(0, 10)].bg, fill);
            },
        );
    }
}

#[test]
fn question_preview_is_a_bounded_markdown_summary() {
    use crate::markdown_render::question_preview;
    for (source, expected) in [
        (
            "Use <main> or <section>?\n\n<div>more</div>",
            "Use <main> or <section>?…",
        ),
        (
            "\x1b[31mUse\x1b[0m \x1b]8;;https://hidden\x1b\\Docs\x1b]8;;\x1b\\?",
            "Use Docs?",
        ),
        ("[](https://hidden)Read [this](https://hidden)", "Read this"),
        ("> 100 ms", "> 100 ms"),
        ("7. Retry", "7. Retry"),
        ("$a*b*c$", "$a*b*c$"),
        (r"\[\frac{x}{z}\]", r"\[\frac{x}{z}\]"),
        ("|x|\nshould be positive?", "|x| should be positive?"),
        (
            "Should `a | b` run\nbefore the backup?",
            "Should a | b run before the backup?",
        ),
        (
            "| [](https://hidden)Name | Size |\n|--:|--|\n| abc | 3 |",
            "Name | Size…",
        ),
        ("```sh\ncd repo\nmake test\n```", "cd repo…"),
        ("Use this?\n\n```sh\ncd repo\nmake test\n```", "Use this?…"),
    ] {
        assert_eq!(question_preview(source).to_string(), expected, "{source}");
    }
    let styled = question_preview("**A** *B* ~~C~~ `a  b`");
    assert_eq!(
        styled,
        Line::from(vec![
            "A".bold(),
            " ".into(),
            "B".italic(),
            " ".into(),
            "C".crossed_out(),
            " ".into(),
            "a  b".underlined()
        ])
    );
    let long = format!("a{}", "\u{301}".repeat(5000));
    assert!(question_preview(&long).to_string().len() < 4096);
    let link = format!("Which [guide](https://hidden/{long})?");
    assert_eq!(question_preview(&link).to_string(), "Which guide…");
}

#[test]
fn short_question_panes_preserve_activity_before_spacing() {
    let mut pane = preview_pane(&["Which way?", "Why?"].map(|title| AsyncUserInputQuestion {
        title: title.into(),
        options: None,
    }));
    let render = |pane: &BottomPane, rows| {
        let gap = ComposerGap::default();
        let bottom = pane.as_renderable_with_options(ComposerRenderOptions {
            composer_gap: Some(&gap),
            ..Default::default()
        });
        let height = pane.composer.desired_height(/*width*/ 48) + rows;
        super::tests::render_snapshot(&bottom, Rect::new(0, 0, 48, height))
            .lines()
            .take(usize::from(rows))
            .map(str::trim)
            .join("\n")
    };
    assert_eq!(render(&pane, 1), "Which way?");
    assert_eq!(render(&pane, 2), "Which way?\n⇧← to answer · 1 of 2");
    pane.set_inline_banner(Some(ActionableBanner {
        actions: vec![SelectionItem {
            name: "Keep working".into(),
            ..Default::default()
        }],
        ..Default::default()
    }));
    assert!(render(&pane, 1).contains("Keep working"));
    pane.set_task_running(/*running*/ true);
    pane.set_pending_thread_approvals(vec!["Robie".into()]);
    assert!(render(&pane, 1).contains("Working"));
    assert!(render(&pane, 7).contains("Approval needed"));
    pane.set_pending_input_preview(vec!["queued".into(); 12], vec![], vec![]);
    let clipped = render(&pane, 7);
    for text in [
        "Working",
        "Approval needed",
        "↳ queued",
        "Which way?",
        "⇧← to answer",
    ] {
        assert!(clipped.contains(text), "{clipped}");
    }
}
