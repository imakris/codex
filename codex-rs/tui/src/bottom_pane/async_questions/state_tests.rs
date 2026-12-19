//! Exercise question drafts, selection, and the constrained terminal viewport.
use super::*;
use crate::render::renderable::Renderable;
use crossterm::event::KeyCode;
use crossterm::event::KeyModifiers;
use pretty_assertions::assert_eq;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

fn editor() -> AsyncQuestions {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut editor = AsyncQuestions::new(
        AppEventSender::new(tx),
        /*has_input_focus*/ true,
        /*enhanced_keys_supported*/ true,
        /*disable_paste_burst*/ true,
        RuntimeKeymap::defaults(),
    );
    editor.append(
        "message",
        &[
            question("First", /*options*/ None),
            question("Second", Some(vec!["Named".into()])),
        ],
    );
    editor
}

fn wrapped_other_editor() -> AsyncQuestions {
    let mut editor = editor();
    editor.clear_pending();
    editor.append(
        "wrapped",
        &[question(
            "Question?",
            Some(vec![
                "First option spans two rows".into(),
                "Second choice spans two rows".into(),
            ]),
        )],
    );
    editor.set_expanded(true);
    editor.select_option(2);
    editor
}

fn painted_text_start(buffer: &Buffer, text: &str) -> (u16, u16) {
    let area = buffer.area;
    (area.y..area.bottom())
        .find_map(|row| {
            (area.x..area.right()).find_map(|column| {
                let suffix = (column..area.right())
                    .map(|x| buffer[(x, row)].symbol())
                    .collect::<String>();
                crate::terminal_hyperlinks::strip_osc8(&suffix)
                    .starts_with(text)
                    .then_some((column, row))
            })
        })
        .unwrap_or_else(|| panic!("missing painted {text:?} in {buffer:?}"))
}

fn question_mouse(
    editor: &mut AsyncQuestions,
    kind: crossterm::event::MouseEventKind,
    position: (u16, u16),
    width: u16,
    height: u16,
) {
    let event = crossterm::event::MouseEvent {
        kind,
        column: position.0,
        row: position.1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(editor.prepare_mouse(event));
    let buffer = render_editor(editor, width, height);
    assert!(
        editor.handle_mouse(event),
        "unhandled {event:?} in {buffer:?}"
    );
}

fn question_copy(editor: &mut AsyncQuestions, expected: &str) {
    use crate::clipboard_copy::CopyStatus;
    assert_eq!(
        editor.copy_selection(
            &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
            |text| {
                assert_eq!(text, expected);
                Ok(CopyStatus::Confirmed)
            },
        ),
        Some((expected.chars().count(), Ok(CopyStatus::Confirmed)))
    );
}

#[test]
fn fenced_question_selection_follows_rendered_command_cells() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    let mut editor = editor();
    editor.clear_pending();
    editor.append(
        "commands",
        &[question(
            "Run these commands:\n\n```powershell\nWrite-Host first\nWrite-Host second\n```",
            None,
        )],
    );
    editor.set_expanded(true);
    let base = render_editor(&editor, 80, 16);
    let start = painted_text_start(&base, "Write-Host first");
    let end = (start.0 + 16, start.1);
    question_mouse(&mut editor, Down(Left), start, 80, 16);
    question_mouse(&mut editor, Drag(Left), end, 80, 16);
    question_mouse(&mut editor, Up(Left), end, 80, 16);

    let highlighted = render_editor(&editor, 80, 16);
    for position in base.area.positions() {
        let mut expected = base[position].clone();
        if position.y == start.1 && (start.0..end.0).contains(&position.x) {
            expected.modifier.toggle(Modifier::REVERSED);
        }
        assert_eq!(highlighted[position], expected, "cell {position:?}");
    }
    question_copy(&mut editor, "Write-Host first");
}

#[test]
fn fenced_question_selection_copies_wrapped_command_without_fences() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    let command = "az functionapp config appsettings list --name sandbox --output table";
    let mut editor = editor();
    editor.clear_pending();
    editor.append(
        "wrapped-command",
        &[question(
            &format!("Run this command:\n\n```powershell\n{command}\n```"),
            None,
        )],
    );
    editor.set_expanded(true);
    let base = render_editor(&editor, 48, 16);
    let start = painted_text_start(&base, "az functionapp");
    let tail = painted_text_start(&base, "table");
    assert!(tail.1 > start.1, "command must wrap in this viewport");
    let end = (tail.0 + 5, tail.1);
    question_mouse(&mut editor, Down(Left), start, 48, 16);
    question_mouse(&mut editor, Drag(Left), end, 48, 16);
    question_mouse(&mut editor, Up(Left), end, 48, 16);
    assert!(
        editor
            .copy_selection(
                &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
                |text| {
                    assert_eq!(text, command);
                    Ok(crate::clipboard_copy::CopyStatus::Unconfirmed)
                },
            )
            .is_some()
    );
    render_editor(&editor, 90, 16);
    question_copy(&mut editor, command);
}

#[test]
fn rendered_question_and_choice_share_selection_offsets() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    let mut editor = editor();
    editor.clear_pending();
    editor.append(
        "formatted-choice",
        &[question(
            "Run **diagnostics**?",
            Some(vec![
                "Use `sandbox` and [Details](https://example.com/diagnostics).".into(),
            ]),
        )],
    );
    editor.set_expanded(true);
    editor.select_option(0);
    let base = render_editor(&editor, 80, 16);
    let start = painted_text_start(&base, "Run diagnostics?");
    let visible_choice =
        if crate::markdown_render::hide_web_link_destination("https://example.com/diagnostics") {
            "Use sandbox and Details."
        } else {
            "Use sandbox and Details (https://example.com/diagnostics)."
        };
    let choice = painted_text_start(&base, visible_choice);
    let end = (choice.0 + visible_choice.len() as u16, choice.1);
    question_mouse(&mut editor, Down(Left), start, 80, 16);
    question_mouse(&mut editor, Drag(Left), end, 80, 16);
    question_mouse(&mut editor, Up(Left), end, 80, 16);
    question_copy(
        &mut editor,
        &format!("Run diagnostics?\n\n{visible_choice}"),
    );
    assert_eq!(editor.selected_option_index(), Some(0));
    assert!(editor.submission.is_none());
}

#[test]
fn rendered_question_selection_respects_wide_and_combining_graphemes() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    let mut editor = editor();
    editor.clear_pending();
    editor.append(
        "unicode-command",
        &[question("Run **診断** using `e\u{301}cho`.", None)],
    );
    editor.set_expanded(true);
    for (visible, expected, columns) in [("診", "診断", 4), ("e\u{301}cho", "e\u{301}cho", 4)] {
        let base = render_editor(&editor, 60, 12);
        let start = painted_text_start(&base, visible);
        let end = (start.0 + columns, start.1);
        question_mouse(&mut editor, Down(Left), start, 60, 12);
        question_mouse(&mut editor, Drag(Left), end, 60, 12);
        question_mouse(&mut editor, Up(Left), end, 60, 12);
        question_copy(&mut editor, expected);
    }
}

#[test]
fn clipped_other_cross_block_copy_excludes_hidden_choices() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    for reverse in [false, true] {
        let mut editor = wrapped_other_editor();
        let buffer = render_editor(&editor, 32, 11);
        assert!(!buffer_text(&buffer).contains("First"));
        let title = painted_text_start(&buffer, "Question?");
        let second = painted_text_start(&buffer, "Second");
        let second_end = (second.0 + 6, second.1);
        let (start, end) = if reverse {
            (second_end, title)
        } else {
            (title, second_end)
        };
        question_mouse(&mut editor, Down(Left), start, 32, 11);
        question_mouse(&mut editor, Drag(Left), end, 32, 11);
        question_mouse(&mut editor, Up(Left), end, 32, 11);
        assert_eq!(
            editor.copy_selection(
                &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
                |text| {
                    // Line scrolling paints the first choice's final row above the second.
                    assert_eq!(text, "Question?\n\nrows\nSecond");
                    Ok(crate::clipboard_copy::CopyStatus::Unconfirmed)
                },
            ),
            Some((22, Ok(crate::clipboard_copy::CopyStatus::Unconfirmed)))
        );
        // Newly visible choice rows were outside the gesture's painted coverage.
        let expanded = render_editor(&editor, 32, 18);
        assert!(buffer_text(&expanded).contains("First"));
        question_copy(&mut editor, "Question?\n\nrows\nSecond");
        assert_eq!(editor.selected_option_index(), Some(2));
        assert_eq!(editor.composer.current_text(), "");
        assert!(editor.submission.is_none());
    }
}

#[test]
fn clipped_question_word_and_line_copy_excludes_hidden_tails() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Up;

    for clicks in [2, 3] {
        let mut editor = editor();
        editor.clear_pending();
        editor.append("clipped", &[question("ABCDEFGHIJKLMNOPQRSTUVWXYZ", None)]);
        editor.set_expanded(true);
        let buffer = render_editor(&editor, 12, 4);
        let start = painted_text_start(&buffer, "ABCDEFGH");
        assert!(!buffer_text(&buffer).contains("IJKL"));
        for _ in 0..clicks {
            question_mouse(&mut editor, Down(Left), start, 12, 4);
            question_mouse(&mut editor, Up(Left), start, 12, 4);
        }
        assert_eq!(
            editor.copy_selection(
                &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
                |text| {
                    assert_eq!(text, "ABCDEFGH");
                    Ok(crate::clipboard_copy::CopyStatus::Unconfirmed)
                },
            ),
            Some((8, Ok(crate::clipboard_copy::CopyStatus::Unconfirmed)))
        );
        render_editor(&editor, 40, 8);
        question_copy(&mut editor, "ABCDEFGH");
    }
}

#[test]
fn question_selection_toggles_painted_fallback_style() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    let mut editor = wrapped_other_editor();
    editor.select_option(1);
    let base = render_editor(&editor, 32, 11);
    let start = painted_text_start(&base, "Second");
    let end = (start.0 + 6, start.1);
    question_mouse(&mut editor, Down(Left), start, 32, 11);
    question_mouse(&mut editor, Drag(Left), end, 32, 11);
    question_mouse(&mut editor, Up(Left), end, 32, 11);
    // The unknown-palette picker paints its keyboard-selected row reversed.
    // Apply that final painted style independently of the test host's color probe.
    let mut painted = base;
    for column in painted.area.x..painted.area.right() {
        painted[(column, start.1)]
            .modifier
            .insert(Modifier::REVERSED);
    }
    let fallback = painted.clone();
    editor.text_selection.borrow().highlight(&mut painted);
    for row in painted.area.y..painted.area.bottom() {
        for column in painted.area.x..painted.area.right() {
            let mut expected = fallback[(column, row)].clone();
            if row == start.1 && (start.0..end.0).contains(&column) {
                expected.modifier.remove(Modifier::REVERSED);
            }
            assert_eq!(painted[(column, row)], expected, "cell ({column}, {row})");
        }
    }
}

#[test]
fn question_pending_copy_tracks_changed_painted_coverage() {
    use crate::clipboard_copy::CopyStatus;
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    let mut editor = editor();
    editor.clear_pending();
    editor.append("coverage", &[question("ABCDEFGHIJKLMNOPQRSTUVWXYZ", None)]);
    editor.set_expanded(true);
    let buffer = render_editor(&editor, 40, 8);
    let start = painted_text_start(&buffer, "ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    let end = (start.0 + 26, start.1);
    question_mouse(&mut editor, Down(Left), start, 40, 8);
    question_mouse(&mut editor, Drag(Left), end, 40, 8);
    question_mouse(&mut editor, Up(Left), end, 40, 8);
    assert_eq!(
        editor.copy_selection(
            &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
            |text| {
                assert_eq!(text, "ABCDEFGHIJKLMNOPQRSTUVWXYZ");
                Ok(CopyStatus::Pending(91))
            },
        ),
        Some((26, Ok(CopyStatus::Pending(91))))
    );
    render_editor(&editor, 12, 4);
    assert_eq!(
        editor.finish_copy(&(91, Ok(CopyStatus::Confirmed)), true),
        None
    );
    question_copy(&mut editor, "ABCDEFGH");

    let buffer = render_editor(&editor, 40, 8);
    let start = painted_text_start(&buffer, "ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    let end = (start.0 + 26, start.1);
    question_mouse(&mut editor, Down(Left), start, 40, 8);
    question_mouse(&mut editor, Drag(Left), end, 40, 8);
    question_mouse(&mut editor, Up(Left), end, 40, 8);
    assert_eq!(
        editor.copy_selection(
            &crate::tui::TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
            |text| {
                assert_eq!(text, "ABCDEFGHIJKLMNOPQRSTUVWXYZ");
                Ok(CopyStatus::Pending(92))
            },
        ),
        Some((26, Ok(CopyStatus::Pending(92))))
    );
    render_editor(&editor, 18, 10);
    assert_eq!(
        editor.finish_copy(&(92, Ok(CopyStatus::Confirmed)), true),
        Some(26)
    );
}

#[test]
fn clipped_other_option_copy_uses_painted_rows() {
    use crate::clipboard_copy::CopyStatus;
    use crate::tui::TuiEvent;
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Drag;
    use crossterm::event::MouseEventKind::Up;

    fn select_word(editor: &mut AsyncQuestions, word: &str, width: u16, height: u16) {
        let buffer = render_editor(editor, width, height);
        let (column, row) = (0..height)
            .find_map(|row| {
                (0..width).find_map(|column| {
                    let suffix = (column..width)
                        .map(|x| buffer[(x, row)].symbol())
                        .collect::<String>();
                    suffix.starts_with(word).then_some((column, row))
                })
            })
            .expect("visible question text");
        for (kind, column) in [
            (Down(Left), column),
            (Drag(Left), column + word.len() as u16),
            (Up(Left), column + word.len() as u16),
        ] {
            let event = crossterm::event::MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            assert!(editor.prepare_mouse(event));
            let rendered = render_editor(editor, width, height);
            assert!(
                editor.handle_mouse(event),
                "unhandled {event:?} in {rendered:?}"
            );
        }
        assert_eq!(
            editor.copy_selection(
                &TuiEvent::Key(KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL)),
                |text| {
                    assert_eq!(text, word);
                    Ok(CopyStatus::Confirmed)
                },
            ),
            Some((word.len(), Ok(CopyStatus::Confirmed)))
        );
    }

    let mut editor = editor();
    editor.clear_pending();
    editor.append(
        "wrapped",
        &[question(
            "Question?",
            Some(vec![
                "First option spans two rows".into(),
                "Second choice spans two rows".into(),
            ]),
        )],
    );
    editor.set_expanded(true);
    editor.select_option(2);
    let buffer = render_editor(&editor, 32, 11);
    assert!(!buffer_text(&buffer).contains("First"));
    assert!(buffer_text(&buffer).contains("Second choice spans two"));
    assert_eq!(editor.option_viewport.borrow().visible, 1..2);
    for word in ["Second", "rows"] {
        select_word(&mut editor, word, 32, 11);
        assert_eq!(editor.selected_option_index(), Some(2));
        assert_eq!(editor.composer.current_text(), "");
        assert_eq!(editor.option_viewport.borrow().visible, 1..2);
        assert!(editor.submission.is_none());
    }

    editor.handle_paste("Typed answer".into());
    select_word(&mut editor, "Typed", 32, 11);
    assert_eq!(editor.composer.current_text(), "Typed answer");
    assert_eq!(editor.selected_option_index(), Some(2));
    assert!(editor.submission.is_none());

    editor.select_option(1);
    select_word(&mut editor, "Second", 32, 11);
    assert_eq!(editor.composer.current_text(), "Typed answer");
    assert_eq!(editor.selected_option_index(), Some(1));
    editor.handle_key_event(KeyCode::Enter.into());
    let submission = editor.submission.expect("answer submitted");
    assert!(!submission.queued);
    let replies = crate::async_question_reply::parse(&submission.text).expect("question reply");
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].answer, "Second choice spans two rows");
}

#[test]
fn completed_requests_keep_large_pastes_and_confirmed_choices_but_drop_untouched_requests() {
    let mut editor = editor();
    editor.set_expanded(/*expanded*/ true);
    let large_answer = "typed answer ".repeat(/*n*/ 200);
    editor.handle_paste(large_answer.clone());
    editor.navigate(/*forward*/ true);
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('2')));
    editor.handle_paste(" other answer ".into());
    editor.append("choice", &[question("Third", Some(vec!["Named".into()]))]);
    editor.append("blank", &[question("Blank?", /*options*/ None)]);
    editor.navigate(/*forward*/ true);
    editor.handle_paste("obsolete Other draft".into());
    editor.select_option(/*index*/ 0);
    render_editor(&editor, /*width*/ 80, /*height*/ 20);
    editor.handle_key_event(KeyCode::Char('1').into());
    assert_eq!(editor.current_question().unwrap().title, "Blank?");

    editor.turn_completed("first-turn");
    assert_eq!(editor.unanswered_count(), 3);
    assert!(editor.expanded);
    assert!(editor.submission.is_none());
    assert_eq!(
        editor.state.pending[0].draft.text_with_pending(),
        large_answer
    );
    assert_eq!(
        editor.state.pending[1].draft.text_with_pending(),
        " other answer "
    );
    assert_eq!(
        editor.state.pending[2].answer,
        DraftAnswer::Choice("Named".into())
    );
    editor.expire_before_turn("next-turn");
    assert_eq!((editor.unanswered_count(), editor.expanded), (0, false));
}

#[test]
fn replay_preserves_drafts_and_does_not_reopen_handled_questions() {
    let mut original = editor();
    original.set_expanded(/*expanded*/ true);
    let first = original.state.pending[0].question_id.clone();
    original.remove_questions(&[first]);
    original.handle_key_event(KeyEvent::from(KeyCode::Char('2')));
    let saved = original.capture();
    for replay_first in [false, true] {
        let mut restored = editor();
        if !replay_first {
            restored.state = QuestionState::default();
        }
        restored.restore(saved.clone());
        restored.append("message", &[question("First", /*options*/ None)]);
        assert_eq!(restored.capture(), saved);
        restored.handle_paste("custom".into());
        restored.go_next_or_submit();
        let submitted = restored.submission.take().unwrap();
        restored.append("late", &[question("Late", /*options*/ None)]);
        restored.remove_questions(&submitted.question_ids);
        restored.append("message", &[question("First", /*options*/ None)]);
        assert_eq!(restored.unanswered_count(), 1);
        assert_eq!(restored.current_question().unwrap().title, "Late");
    }
}

#[test]
fn arrival_preserves_vim_undo_and_navigation_flushes_buffered_input() {
    let mut editor = editor();
    editor.set_expanded(/*expanded*/ true);
    editor.set_vim_enabled(/*enabled*/ true);
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('i')));
    editor.handle_paste("draft".into());
    editor.handle_key_event(KeyEvent::from(KeyCode::Esc));
    editor.append("new", &[question("New", /*options*/ None)]);
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('u')));
    assert_eq!(editor.composer.current_text(), "");
    editor.handle_key_event(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert_eq!(editor.composer.current_text(), "draft");
    editor.set_vim_enabled(/*enabled*/ false);
    editor.composer.set_disable_paste_burst(/*disabled*/ false);
    editor.composer.move_cursor_to_end();
    for ch in "buffered".chars() {
        editor.handle_key_event(KeyEvent::from(KeyCode::Char(ch)));
    }
    assert!(editor.composer.is_in_paste_burst());
    editor.navigate(/*forward*/ true);
    editor.navigate(/*forward*/ false);
    assert_eq!(editor.composer.current_text_with_pending(), "draftbuffered");
    for ch in "skipped".chars() {
        editor.handle_key_event(KeyEvent::from(KeyCode::Char(ch)));
    }
    assert!(editor.composer.is_in_paste_burst());
    editor.handle_key_event(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    editor.composer.flush_pending_input();
    assert_eq!(
        (
            editor.current_question().unwrap().title.as_str(),
            editor.composer.current_text()
        ),
        ("Second", String::new())
    );
}

#[test]
fn long_prompt_keeps_the_active_input_visible() {
    let mut editor = editor();
    editor.state.pending[0].question.title = "A lengthy prompt. ".repeat(30);
    editor.handle_paste("visible answer".into());
    let buffer = render_editor(&editor, /*width*/ 40, /*height*/ 8);
    let text = buffer_text(&buffer);
    assert!(text.contains("visible answer"));
    insta::assert_snapshot!("long_prompt_active_input", text);
}

#[test]
fn wrapped_question_url_keeps_its_complete_destination() {
    let url = "https://github.com/openai/codex/pull/12345?diff=split";
    let mut editor = editor();
    editor.navigate(/*forward*/ true);
    editor.state.pending[1].question.title = format!("Review this change ({url})?");

    let width = 40;
    let full_height = editor.desired_height(width);
    for height in [full_height, 4] {
        let buffer = render_editor(&editor, width, height);
        let linked_text = buffer
            .content
            .iter()
            .filter_map(|cell| {
                let symbol = cell.symbol();
                symbol.contains("\x1b]8;;").then(|| {
                    let text = crate::terminal_hyperlinks::strip_osc8(symbol);
                    assert_eq!(
                        symbol,
                        crate::terminal_hyperlinks::osc8_hyperlink(url, &text)
                    );
                    text
                })
            })
            .collect::<String>();
        if height == full_height {
            assert_eq!(linked_text, url);
            insta::assert_snapshot!(
                "question_wrapped_url",
                crate::terminal_hyperlinks::strip_osc8(&buffer_text(&buffer))
            );
        } else {
            assert!(!linked_text.is_empty());
            assert!(url.starts_with(&linked_text));
            assert_ne!(linked_text, url);
        }
    }
}

#[test]
fn markdown_question_preserves_formatting_and_link_destinations() {
    let url = "https://example.com/diagnostics?view=full";
    let title = format!(
        "Run **this command**:\n\n```sh\nprintf '診断'\n```\nThen review the [diagnostics]({url})?\n"
    );
    let mut rendered = Vec::new();
    for line_ending in ["\n", "\r\n"] {
        let mut editor = editor();
        editor.state.pending[0].question.title = title.replace('\n', line_ending);

        for width in [20, 60] {
            let height = editor.desired_height(width);
            let buffer = render_editor(&editor, width, height);
            let linked_text = buffer
                .content
                .iter()
                .filter_map(|cell| {
                    let symbol = cell.symbol();
                    symbol.contains("\x1b]8;;").then(|| {
                        let text = crate::terminal_hyperlinks::strip_osc8(symbol);
                        assert_eq!(
                            symbol,
                            crate::terminal_hyperlinks::osc8_hyperlink(url, &text)
                        );
                        text
                    })
                })
                .collect::<String>();
            assert!(linked_text.contains("diagnostics"));
            let text = crate::terminal_hyperlinks::strip_osc8(&buffer_text(&buffer));
            if width == 60 {
                let bold_text = buffer
                    .content
                    .iter()
                    .filter(|cell| cell.modifier.contains(Modifier::BOLD))
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>();
                assert!(bold_text.contains("this command"));
                assert!(!bold_text.contains("Run "));
                rendered.push(text);
            }
        }
    }
    assert_eq!(rendered[0], rendered[1]);
    insta::assert_snapshot!("question_multiline", rendered[0]);
}

#[test]
fn wrapped_question_url_selection_copies_only_visible_text() {
    use crossterm::event::MouseButton::Left;
    use crossterm::event::MouseEventKind::Down;
    use crossterm::event::MouseEventKind::Up;

    let url = "https://example.com/diagnostics?view=full";
    for line_ending in ["\n", "\r\n"] {
        for width in [20, 60] {
            let mut editor = editor();
            editor.state.pending[0].question.title = format!("{url}{line_ending}診断 complete");
            let height = editor.desired_height(width);
            let buffer = render_editor(&editor, width, height);
            let sections = editor.layout_sections(
                crate::bottom_pane::selection_popup_common::menu_surface_inset(buffer.area),
            );
            let start = (sections.question_area.x, sections.question_area.y);
            for _ in 0..3 {
                question_mouse(&mut editor, Down(Left), start, width, height);
                question_mouse(&mut editor, Up(Left), start, width, height);
            }
            question_copy(&mut editor, url);
            let next_line = painted_text_start(&buffer, "診");
            for _ in 0..3 {
                question_mouse(&mut editor, Down(Left), next_line, width, height);
                question_mouse(&mut editor, Up(Left), next_line, width, height);
            }
            question_copy(&mut editor, "診断 complete");
        }
    }
}

#[test]
fn selected_other_renders_as_a_dim_placeholder() {
    let mut editor = editor();
    editor.navigate(/*forward*/ true);
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('2')));
    let mut repeat = KeyEvent::from(KeyCode::Char('2'));
    repeat.kind = KeyEventKind::Repeat;
    editor.handle_key_event(repeat);
    assert!(editor.composer.is_empty());
    editor.handle_paste("saved".into());
    editor.handle_key_event(KeyEvent::from(KeyCode::Up));
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('2')));
    editor.handle_key_event(repeat);
    assert_eq!(editor.composer.current_text(), "saved");
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('2')));
    editor.handle_key_event(repeat);
    assert_eq!(editor.composer.current_text(), "saved22");
    editor.on_ctrl_c();
    editor.state.pending[1].question.title = "Long question ".repeat(40);
    let buffer = render_editor(&editor, /*width*/ 50, /*height*/ 10);
    let area = buffer.area;
    assert!(editor.cursor_pos(area).is_some());
    let input = editor.other_input_area(
        editor
            .layout_sections(crate::bottom_pane::selection_popup_common::menu_surface_inset(area))
            .options_area,
    );
    for offset in 0..5 {
        assert_eq!(buffer[(input.x + offset, input.y)].modifier, Modifier::DIM);
    }
    insta::assert_snapshot!("selected_other_placeholder", buffer_text(&buffer));
    editor.state.pending[1].question.title = "Second".into();
    render_editor(&editor, /*width*/ 50, /*height*/ 10);
    editor.set_vim_enabled(/*enabled*/ true);
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('i')));
    editor.handle_paste("draft".into());
    editor.handle_key_event(KeyEvent::from(KeyCode::Esc));
    editor.handle_key_event(KeyEvent::from(KeyCode::Up));
    assert_eq!(editor.selected_option_index(), Some(0));
    editor.handle_key_event(KeyEvent::from(KeyCode::Enter));
    assert!(editor.submission.take().is_some());
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('x')));
    editor.handle_key_event(KeyEvent::from(KeyCode::Esc));
    for _ in 0..2 {
        editor.handle_key_event(KeyEvent::from(KeyCode::Char('u')));
    }
    assert_eq!(editor.composer.current_text(), "");
}

fn page_to(editor: &mut AsyncQuestions, buffer: &mut Buffer, end: &str) {
    for _ in 0..12 {
        if buffer_text(buffer).contains(end) {
            return;
        }
        editor.handle_key_event(KeyCode::PageDown.into());
        editor.render(buffer.area, buffer);
    }
    panic!("paging did not reveal {end}");
}

fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
    (buffer.area.y..buffer.area.bottom())
        .map(|y| {
            (buffer.area.x..buffer.area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn question_choice_remaps_paging_and_inline_feedback() {
    use codex_config::types::KeybindingSpec;
    use codex_config::types::KeybindingsSpec;
    use codex_config::types::TuiKeymap;
    let mut editor = editor();
    editor.navigate(/*forward*/ true);
    editor.state.pending[1].question.options = Some(
        (1..=12)
            .map(|i| format!("Option {i} is long enough to wrap across rows"))
            .collect(),
    );
    let mut config = TuiKeymap::default();
    config.list.move_down = Some(KeybindingsSpec::One(KeybindingSpec("x".into())));
    config.list.accept = Some(KeybindingsSpec::One(KeybindingSpec("f9".into())));
    config.list.jump_top = Some(KeybindingsSpec::One(KeybindingSpec("7".into())));
    editor.set_keymap(&RuntimeKeymap::from_config(&config).unwrap());
    editor.handle_key_event(KeyEvent::from(KeyCode::Down));
    assert_eq!(editor.selected_option_index(), Some(0));
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('x')));
    assert_eq!(editor.selected_option_index(), Some(1));
    let mut buffer = render_editor(&editor, /*width*/ 50, /*height*/ 12);
    let area = buffer.area;
    let visible = editor.option_viewport.borrow().visible.len();
    assert_eq!(visible, 2);
    editor.handle_key_event(KeyEvent::from(KeyCode::PageDown));
    assert_eq!(editor.selected_option_index(), Some(1 + visible));
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('7')));
    assert_eq!(editor.selected_option_index(), Some(0));
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('7')));
    assert_eq!(editor.selected_option_index(), Some(0));
    editor.render(area, &mut buffer);
    insta::assert_snapshot!("question_remapped_choice_footer", buffer_text(&buffer));
}

#[test]
fn question_inline_history_search() {
    let mut editor = editor();
    editor.navigate(/*forward*/ true);
    editor.state.pending[1].question.options =
        Some((1..=12).map(|i| format!("Option {i}")).collect());
    editor.select_option(/*index*/ 12);
    editor
        .composer
        .record_replayed_user_message_history(crate::bottom_pane::HistoryEntry::new(
            "earlier answer".into(),
        ));
    editor.handle_paste("original answer".into());
    let saved = editor.capture();
    editor.handle_key_event(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    editor.handle_key_event(KeyEvent::from(KeyCode::Char('e')));
    let buffer = render_editor(&editor, /*width*/ 50, /*height*/ 12);
    assert!(
        buffer
            .content
            .iter()
            .any(|cell| cell.modifier.contains(Modifier::REVERSED))
    );
    insta::assert_snapshot!("question_inline_history_search", buffer_text(&buffer));
    assert_eq!(editor.capture(), saved);
}

#[test]
fn question_other_remains_visible_at_nine_columns_and_distinguishes_named_other() {
    let mut editor = editor();
    editor.navigate(/*forward*/ true);
    editor.state.pending[1].question.options = Some(vec!["Other".into()]);
    editor.handle_paste("other".into());
    editor.on_ctrl_c();
    editor.handle_key_event(KeyEvent::from(KeyCode::Up));
    let buffer = render_editor(&editor, /*width*/ 50, /*height*/ 12);
    insta::assert_snapshot!("question_named_other", buffer_text(&buffer));
    editor.select_option(/*index*/ 1);
    editor.handle_paste("x".into());
    let buffer = render_editor(&editor, /*width*/ 9, /*height*/ 8);
    let narrow = buffer.area;
    assert!(editor.cursor_pos(narrow).is_some());
    assert!(buffer.content.iter().any(|cell| cell.symbol() == "x"));
    insta::assert_snapshot!("question_narrow_other", buffer_text(&buffer));
}

#[test]
fn horizontally_clipped_choice_cannot_be_submitted() {
    let mut editor = editor();
    editor.state.pending.remove(/*index*/ 0);
    editor.state.pending[0].question.options = Some(vec!["界".into(), "x".into()]);
    editor.restore_current_draft();

    let area = Rect::new(0, 0, 6, 4);
    let mut buffer = Buffer::empty(area);
    editor.render_scrollable_options(area, &mut buffer, &editor.option_rows(area.width));
    editor.go_next_or_submit();
    assert!(editor.submission.is_none());
    // A numbered shortcut still submits another choice that was fully painted.
    editor.handle_key_event(KeyCode::Char('2').into());
    assert!(editor.submission.take().is_some());

    editor.select_option(/*index*/ 0);
    let area = Rect::new(0, 0, 8, 4);
    let mut buffer = Buffer::empty(area);
    editor.render_scrollable_options(area, &mut buffer, &editor.option_rows(area.width));
    editor.go_next_or_submit();
    assert!(editor.submission.is_some());
}

#[test]
fn question_options_reserve_wrapped_height_at_the_width_boundary() {
    let mut editor = editor();
    editor.state.pending.remove(/*index*/ 0);
    editor.state.pending[0].question.options =
        Some(vec!["abcdefgh *ijklmno*".into(), "pqrstuvw xyzabcd".into()]);
    editor.restore_current_draft();

    // The five-column option prefix makes each named choice exactly 21 columns.
    assert_eq!(
        (
            editor.answer_height(/*width*/ 20, &editor.option_rows(/*width*/ 20)),
            editor.answer_height(/*width*/ 21, &editor.option_rows(/*width*/ 21)),
        ),
        (5, 3)
    );
    let width = 24;
    let buffer = render_editor(&editor, width, editor.desired_height(width));
    assert_eq!(editor.option_viewport.borrow().visible, 0..3);

    editor.restore_current_draft();
    // Two padding rows and the question leave only one line of the selected two-line option.
    let clipped = render_editor(&editor, width, /*height*/ 4);
    assert_eq!(editor.option_viewport.borrow().visible, 0..0);
    editor.go_next_or_submit();
    assert!(editor.submission.is_none());
    insta::assert_snapshot!(
        "question_options_width_boundary",
        format!(
            "Full height:\n{}\n\nClipped:\n{}",
            buffer_text(&buffer),
            buffer_text(&clipped),
        )
    );
}

#[test]
fn question_other_excludes_clipped_options_at_the_width_boundary() {
    let mut editor = editor();
    editor.state.pending.remove(/*index*/ 0);
    editor.state.pending[0].question.options =
        Some(vec!["abcdefgh ijklmno".into(), "pqrstuvw xyzabcd".into()]);
    editor.select_option(/*index*/ 2);

    // Other keeps one input row, leaving too little room for a complete named choice.
    let area = Rect::new(
        /*x*/ 0, /*y*/ 0, /*width*/ 20, /*height*/ 2,
    );
    let mut buffer = Buffer::empty(area);
    editor.render_inline_options(area, &mut buffer, &editor.option_rows(area.width));
    assert_eq!(editor.option_viewport.borrow().visible, 0..0);
    insta::assert_snapshot!(
        "question_other_clipped_width_boundary",
        buffer_text(&buffer)
    );
}

#[test]
fn question_wrapped_options_and_other_share_the_text_indent() {
    let mut editor = editor();
    editor.state.pending.remove(0);
    editor.state.pending[0].question.options = Some(vec![
        "A suggested answer that is long enough to wrap across multiple rows".into(),
    ]);
    editor.restore_current_draft();
    let buffer = render_editor(&editor, /*width*/ 36, /*height*/ 16);
    insta::assert_snapshot!("question_wrapped_named_option", buffer_text(&buffer));
    let options = editor.state.pending[0].question.options.as_mut().unwrap();
    options.insert(
        0,
        "Another suggested answer that wraps over several rows before the selected option".into(),
    );
    editor.select_option(/*index*/ 1);
    let clipped = render_editor(&editor, /*width*/ 36, /*height*/ 10);
    insta::assert_snapshot!("question_wrapped_selected_option", buffer_text(&clipped));
    render_editor(&editor, /*width*/ 0, /*height*/ 0);
    editor.go_next_or_submit();
    assert!(editor.submission.is_none());
    render_editor(&editor, /*width*/ 36, /*height*/ 6);
    editor.go_next_or_submit();
    assert!(editor.submission.is_none());
    insta::assert_snapshot!(
        "question_clipped_choice_rejected",
        buffer_text(&render_editor(
            &editor, /*width*/ 50, /*height*/ 8
        ))
    );
    render_editor(&editor, /*width*/ 80, /*height*/ 20);
    editor.go_next_or_submit();
    assert!(editor.submission.take().is_some());
    editor.append(
        "many",
        &[question("Bounded", Some(vec!["x".repeat(41); 1000]))],
    );
    editor.navigate(/*forward*/ true);
    assert_eq!(editor.options().len(), 32);
    render_editor(&editor, /*width*/ 50, /*height*/ 10);
    let height = editor.desired_height(/*width*/ 50);
    assert_eq!(editor.option_viewport.borrow().visible.len(), 2);
    editor.handle_key_event(KeyEvent::from(KeyCode::End));
    assert_eq!(editor.desired_height(/*width*/ 50), height);
    assert_eq!(
        editor.current_answer().unwrap().options_state,
        ScrollState {
            selected_idx: Some(editor.options_len() - 1),
            scroll_top: editor.options_len() - editor.option_viewport.borrow().visible.len(),
        }
    );
    editor.handle_key_event(KeyEvent::from(KeyCode::Up));
    render_editor(&editor, /*width*/ 80, /*height*/ 80);
    assert_eq!(
        editor.option_viewport.borrow().visible,
        0..editor.options_len()
    );
    editor.state.pending[editor.state.current_idx]
        .question
        .title = "Long question ".repeat(3 * 65_536);
    assert_eq!(editor.desired_height(/*width*/ 50), u16::MAX);
    let clipped = render_editor(&editor, /*width*/ 50, /*height*/ 3);
    editor.go_next_or_submit();
    assert!(editor.submission.is_none());
    insta::assert_snapshot!("question_clipped_prompt", buffer_text(&clipped));
    editor.state.pending.last_mut().unwrap().question.title = "Question".into();
    for action in ["move_left", "move_right", "cancel"] {
        let config = toml::from_str(&format!("[list]\n{action} = '1'")).unwrap();
        editor.set_keymap(&RuntimeKeymap::from_config(&config).unwrap());
        editor.set_expanded(/*expanded*/ true);
        render_editor(&editor, /*width*/ 80, /*height*/ 80);
        for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            editor.handle_key_event(KeyEvent::new(KeyCode::Char('1'), modifiers));
            assert!(editor.submission.is_none());
        }
        editor.handle_key_event(KeyEvent::from(KeyCode::Char('1')));
        assert_eq!(editor.expanded, action != "cancel");
        assert!(editor.submission.is_none());
    }
}

#[test]
fn question_wrapped_other_shares_the_text_indent() {
    let mut editor = editor();
    editor.state.pending.remove(0);
    editor.state.pending[0].question.options = Some(vec![
        "A suggested answer that is long enough to wrap across multiple rows".into(),
    ]);
    editor.select_option(/*index*/ 1);
    editor.handle_paste("An alternative answer that wraps across several option rows".into());
    let buffer = render_editor(&editor, /*width*/ 36, /*height*/ 16);
    insta::assert_snapshot!("question_wrapped_other", buffer_text(&buffer));
    editor.composer.clear_for_ctrl_c();
    editor.handle_paste(" \n ".into());
    editor.select_option(/*index*/ 0);
    assert_eq!(editor.other_label(), "Other");
    editor.select_option(/*index*/ 1);
    editor
        .composer
        .set_text_content("long draft\n".repeat(1000), Vec::new(), Vec::new());
    editor.composer.move_cursor_to_end();
    let buffer = render_editor(&editor, /*width*/ 50, /*height*/ 18);
    assert_eq!(editor.cursor_pos(buffer.area), Some((7, 12)));
    insta::assert_snapshot!("question_capped_other", buffer_text(&buffer));
    editor.select_option(/*index*/ 0);
    assert!(editor.other_label().len() <= 128);
    editor.state.pending[0].draft.text = format!("a{}", "\u{301}".repeat(10_000));
    assert!(editor.other_label().len() <= 512);
}

fn question(title: &str, options: Option<Vec<String>>) -> AsyncUserInputQuestion {
    AsyncUserInputQuestion {
        title: title.into(),
        options,
    }
}

fn render_editor(editor: &AsyncQuestions, width: u16, height: u16) -> Buffer {
    let area = Rect::new(/*x*/ 0, /*y*/ 0, width, height);
    let mut buffer = Buffer::empty(area);
    editor.render(area, &mut buffer);
    buffer
}

#[test]
fn existing_cross_context_keymaps_load_without_misleading_submit_hints() {
    for action in ["interrupt_turn", "edit_queued_message"] {
        let config =
            toml::from_str(&format!("[chat]\n{action} = 'f12'\n[list]\naccept = 'f12'")).unwrap();
        let keymap = RuntimeKeymap::from_config(&config).unwrap();
        let mut editor = editor();
        editor.navigate(/*forward*/ true);
        editor.set_keymap(&keymap);
        insta::allow_duplicates! { insta::assert_snapshot!(editor.footer_lines(/*width*/ 100, /*option_tip*/ None)[0].to_string(), @"⌃] skip   ⇧→ prev question"); }
        editor.handle_key_event(KeyEvent::from(KeyCode::F(12)));
        assert!(editor.submission.is_none());
    }
}

#[test]
fn question_navigation_resets_history_recall() {
    let mut editor = editor();
    for text in ["older", "newer"] {
        editor.composer.record_replayed_user_message_history(
            crate::bottom_pane::HistoryEntry::new(text.into()),
        );
    }
    editor.handle_key_event(KeyCode::Up.into());
    assert_eq!(editor.composer.current_text(), "newer");
    editor.navigate(/*forward*/ true);
    editor.navigate(/*forward*/ false);
    editor.handle_key_event(KeyCode::Up.into());
    assert_eq!(editor.composer.current_text(), "newer");
}

#[test]
fn named_choices_share_selection_while_other_keeps_its_inline_cursor() {
    crate::terminal_palette::with_test_default_colors(
        crate::terminal_probe::DefaultColors {
            fg: (30, 30, 30),
            bg: (255, 255, 255),
        },
        || {
            let mut editor = editor();
            let buffer = render_editor(&editor, /*width*/ 40, /*height*/ 16);
            let cursor = editor.cursor_pos(buffer.area).unwrap();
            assert_eq!(buffer[cursor].bg, buffer[(0, 0)].bg);
            let row = buffer_text(&buffer)
                .lines()
                .position(|row| row.contains("enter next"))
                .unwrap();
            let key = &buffer[(2, row as u16)];
            let hint = crate::footer_hint::shortcut("enter", "next");
            assert_eq!(
                key.fg,
                crate::style::readable_color_on(hint.spans[0].style.fg.unwrap(), Some(key.bg))
            );
            editor.navigate(/*forward*/ true);
            editor.state.pending[1].question.options =
                Some(vec!["*Named* [guide](https://example.com)".into()]);
            let linked_g = crate::terminal_hyperlinks::osc8_hyperlink("https://example.com", "g");
            for width in [40, 80] {
                editor.select_option(/*index*/ 0);
                let buffer = render_editor(&editor, width, /*height*/ 16);
                assert!(buffer.content.iter().any(|cell| cell.symbol() == linked_g));
                let cell = buffer
                    .content
                    .iter()
                    .find(|cell| cell.symbol() == "N")
                    .unwrap();
                assert_eq!(cell.bg, crate::bottom_pane::selection_style().bg.unwrap());
                assert!(cell.modifier.contains(Modifier::ITALIC));
                editor.select_option(/*index*/ 1);
                let buffer = render_editor(&editor, width, /*height*/ 16);
                let cursor = editor.cursor_pos(buffer.area).unwrap();
                assert_eq!(buffer[cursor].symbol(), "O");
                assert_eq!(buffer[cursor].bg, buffer[(0, 0)].bg);
                assert_ne!(
                    buffer[cursor].bg,
                    crate::bottom_pane::selection_style().bg.unwrap()
                );
            }
        },
    );
}

#[test]
fn resolving_another_question_preserves_the_displayed_choice() {
    let mut editor = editor();
    editor.navigate(/*forward*/ true);
    render_editor(&editor, /*width*/ 40, /*height*/ 12);
    let first_id = editor.state.pending[0].question_id.clone();
    assert!(!editor.resolve_answers(&[first_id]));
    editor.go_next_or_submit();
    assert!(editor.submission.is_some());
}

#[test]
fn answered_questions_do_not_reopen_when_history_precedes_local_drafts() {
    let mut original = editor();
    let saved = original.capture();
    original.resolve_answers(&["unknown".into()]);
    assert_eq!(original.state.pending, saved.pending);
    let mut restored = editor();
    restored.state = QuestionState::default();
    restored.resolve_answers(&[r#"["request_user_input_async","message",0]"#.into()]);
    restored.append(
        "message",
        &[
            question("First", /*options*/ None),
            question("Second", /*options*/ None),
        ],
    );
    assert_eq!(restored.unanswered_count(), 1);
    restored.restore(saved);
    assert_eq!(restored.state.pending, original.state.pending[1..]);
    // Legacy desktop replies refer to the entire source message.
    restored.resolve_answers(&["message".into()]);
    assert_eq!(restored.unanswered_count(), 0);
    assert!(restored.composer.is_empty());
}

#[test]
fn oversized_question_ids_keep_questions_answerable_without_echoing_the_id() {
    let mut editor = editor();
    editor.clear_pending();
    editor.append(&"x".repeat(1024), &[question("Question", /*options*/ None)]);
    assert_eq!(editor.unanswered_count(), 1);
    editor.set_expanded(/*expanded*/ true);
    editor.handle_paste("Answer".into());
    editor.append("skip", &[question("Skip?", /*options*/ None)]);
    let submitted = editor.state.pending[0].question_id.clone();
    let skipped = editor.state.pending[1].question_id.clone();
    editor.go_next_or_submit();
    render_editor(&editor, /*width*/ 80, /*height*/ 12);
    editor.skip();
    let submission = editor.submission.expect("submitted answer");
    assert_eq!(submission.question_ids, [submitted, skipped]);
    assert_eq!(submission.text, "> Question\n\nAnswer");
}

#[test]
fn scrolling_an_oversized_choice_preserves_selection_and_requires_reading_every_line() {
    let mut editor = editor();
    editor.state.pending.remove(/*index*/ 0);
    editor.state.pending[0].question.options = Some(vec![
        "Preceding choice".into(),
        format!("Line 1.\n\n{}End of choice.", "More.\n\n".repeat(12)),
        "Second choice".into(),
    ]);
    editor.select_option(/*index*/ 1);
    let mut buffer = render_editor(&editor, /*width*/ 40, /*height*/ 12);
    let area = buffer.area;
    // Repeated page keys before painting must not authorize skipped middle lines.
    for _ in 0..2 {
        editor.handle_key_event(KeyCode::PageDown.into());
    }
    editor.render(area, &mut buffer);
    editor.go_next_or_submit();
    assert!(editor.submission.is_none());

    for _ in 0..2 {
        editor.handle_key_event(KeyCode::PageUp.into());
    }
    editor.render(area, &mut buffer);
    editor.handle_key_event(KeyCode::PageDown.into());
    editor.render(area, &mut buffer);
    assert!(!buffer_text(&buffer).contains("Line 1."));
    page_to(&mut editor, &mut buffer, "End of choice.");
    assert_eq!(editor.selected_option_index(), Some(1));
    // Returning to the start must not scroll above this choice and revoke submission.
    for _ in 0..12 {
        if buffer_text(&buffer).contains("Line 1.") {
            break;
        }
        editor.handle_key_event(KeyCode::PageUp.into());
        editor.render(area, &mut buffer);
    }
    assert!(buffer_text(&buffer).contains("Line 1."));
    // A taller terminal does not invalidate lines already read at the same width.
    render_editor(&editor, /*width*/ 40, /*height*/ 13);
    editor.go_next_or_submit();
    assert!(editor.submission.take().is_some());

    editor.select_option(editor.options().len());
    editor.handle_paste("My answer".into());
    editor.render(area, &mut buffer);
    editor.handle_key_event(KeyCode::PageUp.into());
    editor.render(area, &mut buffer);
    assert!(buffer_text(&buffer).contains("My answer"));
    assert!(editor.cursor_pos(area).is_some());
}

#[test]
fn paging_waits_for_the_current_choice_to_be_rendered() {
    let mut editor = editor();
    editor.state.pending.remove(/*index*/ 0);
    editor.state.pending[0].question.options = Some(vec![
        "First choice".into(),
        "Oversized choice.\n\n".repeat(20),
        "Third choice".into(),
    ]);
    let mut buffer = render_editor(&editor, /*width*/ 40, /*height*/ 12);
    editor.handle_key_event(KeyCode::Down.into());
    editor.handle_key_event(KeyCode::PageDown.into());
    assert_eq!(editor.selected_option_index(), Some(1));
    editor.render(buffer.area, &mut buffer);
    editor.handle_key_event(KeyCode::PageDown.into());
    assert_eq!(editor.selected_option_index(), Some(1));
}

#[test]
fn leaving_a_clipped_choice_cannot_submit_it_or_the_previous_choice() {
    for key in [KeyCode::Down, KeyCode::Char('2')] {
        let mut editor = editor();
        editor.state.pending[0].question.options =
            Some(vec!["Stable".into(), "Canary ".repeat(/*n*/ 60)]);
        editor.select_option(/*index*/ 0);
        editor.set_expanded(/*expanded*/ true);
        render_editor(&editor, /*width*/ 30, /*height*/ 10);
        editor.go_next_or_submit();
        assert!(editor.navigate(/*forward*/ false));
        render_editor(&editor, /*width*/ 30, /*height*/ 10);
        editor.handle_key_event(key.into());
        render_editor(&editor, /*width*/ 30, /*height*/ 10);
        assert!(editor.navigate(/*forward*/ true));
        render_editor(&editor, /*width*/ 30, /*height*/ 10);
        editor.skip();
        assert!(editor.submission.is_none(), "{key:?}");
    }
}

#[test]
fn empty_paste_does_not_queue_another_answer() {
    let mut editor = editor();
    editor.append("last", &[question("Last?", /*options*/ None)]);
    editor.set_expanded(/*expanded*/ true);
    editor.handle_paste("first".into());
    editor.confirm_answer(/*queued*/ true);
    assert!(editor.navigate(/*forward*/ false));
    editor
        .composer
        .set_text_content(String::new(), vec![], vec![]);
    editor.handle_paste(" ".repeat(/*n*/ 5000));
    assert!(editor.navigate(/*forward*/ true));
    editor.handle_paste("Linux".into());
    editor.go_next_or_submit();
    let panel = buffer_text(&render_editor(
        &editor, /*width*/ 80, /*height*/ 18,
    ));
    assert!(panel.contains("skip and send"), "{panel}");
    editor.skip();
    let reply = editor.submission.unwrap();
    assert!(!reply.queued);
    assert_eq!(
        crate::async_question_reply::display_text(&reply.text).unwrap(),
        "> Second\n\nLinux"
    );
}
