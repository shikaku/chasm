use super::*;

#[gpui::test]
fn empty_marked_paste_has_its_own_undo_step(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = cx.add_window_view(|_, cx| Editor::new("keep", cx));
    let cx = &mut cx;
    editor.update_in(cx, |editor, window, cx| {
        editor.select_range(0..4, cx);
        editor.paste_text_marked("", 1, window, cx);
        assert_eq!(editor.text(), "keep");
        assert_eq!(editor.buffer.undo_mark(), Some(1));
        assert!(editor.undo(cx));
        assert_eq!(editor.buffer.redo_mark(), Some(1));
    });
}

#[gpui::test]
fn deleting_a_chip_does_not_join_the_next_backspace(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = cx.add_window_view(|_, cx| Editor::new("a @chip", cx));
    let cx = &mut cx;
    editor.update_in(cx, |editor, window, cx| {
        let chip = Chip {
            range: 2..7,
            icon: None,
            icon_color: gpui::red(),
            label: vec![("chip".into(), gpui::red())],
            background: gpui::blue(),
            border: None,
            tooltip: None,
            held: false,
        };
        for selection in [2..2, 2..7] {
            editor.set_chips(vec![chip.clone()], cx);
            editor.select_range(selection.clone(), cx);
            if selection.is_empty() {
                editor.delete_by(true, Buffer::delete_forward, window, cx);
            } else {
                editor.delete_by(false, Buffer::backspace, window, cx);
            }
            assert_eq!(editor.text(), "a ");
            editor.delete_by(false, Buffer::backspace, window, cx);
            assert_eq!(editor.text(), "a");
            editor.undo(cx);
            assert_eq!(editor.text(), "a ");
            editor.undo(cx);
            assert_eq!(editor.text(), "a @chip");
            assert_eq!(editor.selected_range(), selection);
        }
    });
}

#[test]
fn added_ranges_stay_ordered_and_replace_overlaps() {
    let mut ranges = Vec::new();
    add_range(&mut ranges, 10..20);
    add_range(&mut ranges, 0..5);
    add_range(&mut ranges, 30..40);
    assert_eq!(ranges, [0..5, 10..20, 30..40]);
    // Touching ranges don't overlap.
    add_range(&mut ranges, 5..10);
    assert_eq!(ranges, [0..5, 5..10, 10..20, 30..40]);
    add_range(&mut ranges, 15..35);
    assert_eq!(ranges, [0..5, 5..10, 15..35]);
    add_range(&mut ranges, 3..3);
    assert_eq!(ranges, [0..5, 5..10, 15..35]);
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
fn mouse_selection_writes_primary_without_clobbering_on_select_all(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton};

    cx.update(init);
    let (editor, mut cx) = cx.add_window_view(|_, cx| Editor::new("hello world", cx));
    let cx = &mut cx;
    cx.run_until_parked_with_frame();

    let primary = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Primary)
                .and_then(|item| item.text())
        })
    };
    let clipboard = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        })
    };
    let pos_at = |offset: usize, cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            let rect = editor
                .layout
                .as_ref()
                .expect("editor laid out")
                .caret_bounds(offset, Affinity::Downstream);
            rect.center()
        })
    };

    cx.update(|_, cx| {
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string("clipboard-kept".into()),
        );
    });

    // Drag selects "hello" and writes PRIMARY without touching CLIPBOARD.
    let p0 = pos_at(0, cx);
    let p5 = pos_at(5, cx);
    cx.simulate_mouse_down(p0, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(p5, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(p5, MouseButton::Left, Modifiers::none());
    assert_eq!(editor.read_with(cx, |e, _| e.selected_range()), 0..5);
    assert_eq!(primary(cx).as_deref(), Some("hello"));
    assert_eq!(clipboard(cx).as_deref(), Some("clipboard-kept"));

    // Plain click (empty selection) leaves PRIMARY untouched.
    let p7 = pos_at(7, cx);
    cx.simulate_mouse_down(p7, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(p7, MouseButton::Left, Modifiers::none());
    assert_eq!(primary(cx).as_deref(), Some("hello"));

    // Programmatic SelectAll (Ctrl+A) must NOT clobber PRIMARY, even mid-drag.
    cx.update(|_, cx| {
        write_primary_text(cx, "kept-primary");
    });
    cx.simulate_keystrokes("ctrl-a");
    assert_eq!(editor.read_with(cx, |e, _| e.selected_range()), 0..11);
    assert_eq!(primary(cx).as_deref(), Some("kept-primary"));
    cx.simulate_mouse_down(p0, MouseButton::Left, Modifiers::none());
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_mouse_up(p0, MouseButton::Left, Modifiers::none());
    assert_eq!(editor.read_with(cx, |e, _| e.selected_range()), 0..11);
    assert_eq!(primary(cx).as_deref(), Some("kept-primary"));

    // Unfocused select_all_on_focus_click (e.g. browser address bar) must NOT clobber PRIMARY.
    cx.update(|window, cx| {
        window.blur(cx);
        cx.write_clipboard(
            gpui::ClipboardKind::Primary,
            ClipboardItem::new_string("user-primary".into()),
        );
    });
    editor.update(cx, |editor, _| editor.set_select_all_on_focus_click(true));
    cx.simulate_mouse_down(p5, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(p5, MouseButton::Left, Modifiers::none());
    assert_eq!(editor.read_with(cx, |e, _| e.selected_range()), 0..11);
    assert_eq!(primary(cx).as_deref(), Some("user-primary"));
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
fn middle_click_and_shift_insert_paste_primary(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton};

    cx.update(init);
    let (editor, mut cx) = cx.add_window_view(|_, cx| Editor::new("hello world", cx));
    let cx = &mut cx;
    cx.run_until_parked_with_frame();

    let pos_at = |offset: usize, cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            editor
                .layout
                .as_ref()
                .expect("editor laid out")
                .caret_bounds(offset, Affinity::Downstream)
                .center()
        })
    };

    // Unfocused editor with select_all_on_focus_click + existing selection:
    // middle click focuses, skips select_all_on_focus_click, collapses selection to click pos, and pastes PRIMARY.
    editor.update(cx, |editor, cx| {
        editor.set_select_all_on_focus_click(true);
        editor.select_range(0..5, cx);
    });
    cx.update(|window, cx| {
        window.blur(cx);
        cx.write_clipboard(
            gpui::ClipboardKind::Primary,
            ClipboardItem::new_string("!".into()),
        );
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string("CLIP".into()),
        );
    });
    let p5 = pos_at(5, cx);
    cx.simulate_mouse_down(p5, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(p5, MouseButton::Middle, Modifiers::none());
    cx.update(|window, cx| {
        assert!(editor.read(cx).focus_handle(cx).is_focused(window));
    });
    assert_eq!(
        editor.read_with(cx, |e, _| e.text().to_owned()),
        "hello! world"
    );
    assert_eq!(editor.read_with(cx, |e, _| e.selected_range()), 6..6);

    // Shift+Insert pastes PRIMARY at current selection (replacing selected text).
    editor.update(cx, |editor, cx| editor.select_range(7..12, cx));
    cx.update(|_, cx| {
        cx.write_clipboard(
            gpui::ClipboardKind::Primary,
            ClipboardItem::new_string("linux".into()),
        );
    });
    cx.simulate_keystrokes("shift-insert");
    assert_eq!(
        editor.read_with(cx, |e, _| e.text().to_owned()),
        "hello! linux"
    );

    // Read-only editor focuses on middle click and ignores both middle-click and Shift+Insert pastes.
    editor.update(cx, |editor, cx| editor.set_read_only(true, cx));
    cx.update(|window, cx| window.blur(cx));
    let p0 = pos_at(0, cx);
    cx.simulate_mouse_down(p0, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(p0, MouseButton::Middle, Modifiers::none());
    cx.update(|window, cx| {
        assert!(editor.read(cx).focus_handle(cx).is_focused(window));
    });
    assert_eq!(
        editor.read_with(cx, |e, _| e.text().to_owned()),
        "hello! linux"
    );
    cx.simulate_keystrokes("shift-insert");
    assert_eq!(
        editor.read_with(cx, |e, _| e.text().to_owned()),
        "hello! linux"
    );
}

fn vim_editor(
    text: &str,
    cx: &mut gpui::TestAppContext,
) -> (gpui::Entity<Editor>, gpui::VisualTestContext) {
    cx.update(|cx| {
        init(cx);
        cx.bind_keys([
            KeyBinding::new("escape", VimEscape, Some("Editor && vim")),
            KeyBinding::new("enter", VimDown, Some("Editor && vim_visual")),
        ]);
    });
    let (editor, mut cx) = cx.add_window_view(|_, cx| {
        let mut editor = Editor::new(text, cx);
        editor.set_vim(true, cx);
        editor
    });
    editor.update_in(&mut cx, |editor, window, cx| {
        window.focus(&editor.focus_handle, cx);
        editor.select_range(0..0, cx);
    });
    cx.run_until_parked_with_frame();
    (editor, cx)
}

#[gpui::test]
fn vim_keys_are_text_only_in_insert_mode(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("", cx);
    let cx = &mut cx;
    let state = |cx: &mut gpui::VisualTestContext| {
        editor.read_with(cx, |e, _| {
            let caret = e.selected_range();
            (e.text().to_owned(), caret, e.vim_mode().unwrap())
        })
    };
    cx.simulate_input("one two");
    assert_eq!(state(cx), ("one two".to_owned(), 7..7, VimMode::Insert));
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), ("one two".to_owned(), 6..6, VimMode::Normal));
    // Keys that are no command type nothing either.
    cx.simulate_input("bzq");
    assert_eq!(state(cx), ("one two".to_owned(), 4..4, VimMode::Normal));
    cx.simulate_keystrokes("shift-d");
    assert_eq!(state(cx).0, "one ");
    cx.simulate_keystrokes("$ backspace delete tab");
    assert_eq!(state(cx), ("on ".to_owned(), 2..2, VimMode::Normal));
    // An arrow isn't the character `f` waits for.
    cx.simulate_keystrokes("d f left u u");
    assert_eq!(state(cx).0, "one two");
    cx.simulate_keystrokes("0 v right enter escape");
    assert_eq!(state(cx).2, VimMode::Normal);
    // Another layout's letters are commands, and what `f` looks for.
    cx.simulate_keystrokes("0 i");
    cx.simulate_input("дом ");
    cx.simulate_keystrokes("escape 0");
    for key in ["f->а", "j->о", "x->ч"] {
        let key = gpui::Keystroke::parse(key).unwrap();
        cx.update(|window, cx| window.dispatch_keystroke(key, cx));
    }
    assert_eq!(state(cx).0, "дм one two");
}

#[gpui::test]
fn vim_normal_mode_keeps_a_caret_the_host_sets_on_a_character(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("abc", cx);
    let cx = &mut cx;
    cx.simulate_keystrokes("escape");
    editor.update(cx, |e, cx| {
        e.select_range(3..3, cx);
        assert_eq!(e.selected_range(), 2..2);
        assert_eq!(e.block_caret(), Some(2..3));
        // Text the host types for the user goes where it asks.
        e.start_typing(cx);
        e.select_range(3..3, cx);
        assert_eq!(e.selected_range(), 3..3);
        assert_eq!(e.block_caret(), None);
    });
    // Without its Vim keys it is a plain editor again.
    cx.simulate_keystrokes("escape");
    editor.update(cx, |e, cx| e.set_vim(false, cx));
    cx.simulate_input("x");
    assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), "abxc");
}

#[gpui::test]
fn vim_moves_by_visual_rows(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor(&"word ".repeat(400), cx);
    let cx = &mut cx;
    cx.simulate_keystrokes("escape");
    let caret = |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |e, _| e.selected_range());
    cx.simulate_keystrokes("g j");
    let row = caret(cx).start;
    assert!(row > 0, "a wrapped row down");
    cx.simulate_keystrokes("g j g k g k");
    assert_eq!(caret(cx), 0..0);
    cx.simulate_keystrokes("v g j");
    assert_eq!(caret(cx), 0..row + 1);
}

#[gpui::test]
fn vim_leaves_what_the_host_changes_alone(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("", cx);
    let cx = &mut cx;
    let text = |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |e, _| e.text().to_owned());
    // A count typed for one text isn't for the next, sent or recalled.
    for recalled in [false, true] {
        cx.simulate_keystrokes("escape 3 i");
        cx.simulate_input("hello");
        editor.update(cx, |e, cx| {
            if recalled {
                e.replace_all("", cx);
            } else {
                e.set_text("", cx);
            }
        });
        cx.simulate_input("world");
        cx.simulate_keystrokes("escape");
        assert_eq!(text(cx), "world", "recalled: {recalled}");
        editor.update(cx, |e, cx| e.set_text("", cx));
    }
    // Nor is a half-typed command, though the caret stays where it was.
    for command in ["d", "3"] {
        editor.update(cx, |e, cx| e.set_text("abc", cx));
        cx.simulate_keystrokes("0");
        cx.simulate_keystrokes(command);
        editor.update(cx, |e, cx| e.set_text("", cx));
        cx.simulate_keystrokes("i");
        cx.simulate_input("hi");
        cx.simulate_keystrokes("escape");
        assert_eq!(text(cx), "hi", "after {command}");
    }
}

#[gpui::test]
fn vim_keys_leave_a_read_only_text(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("abc", cx);
    let cx = &mut cx;
    cx.simulate_keystrokes("escape 2 i");
    cx.simulate_input("x");
    editor.update(cx, |e, cx| e.set_read_only(true, cx));
    for key in ["escape", "delete", "backspace", "x"] {
        cx.simulate_keystrokes(key);
        let text = editor.read_with(cx, |e, _| e.text().to_owned());
        assert_eq!(text, "xabc", "{key}");
    }
    // The arrows still move.
    cx.simulate_keystrokes("right right");
    assert_eq!(editor.read_with(cx, |e, _| e.selected_range()), 2..2);
}

#[gpui::test]
fn vim_moves_onto_a_shorter_wrapped_row(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("", cx);
    let cx = &mut cx;
    // The first row ends where the long word wraps to the second.
    let draft = format!("short {} tail", "x".repeat(60));
    editor.update(cx, |e, cx| {
        let style = EditorStyle {
            font_size: px(24.),
            ..e.style.clone()
        };
        e.set_style(style, cx);
        e.set_text(&draft, cx);
    });
    cx.simulate_resize(gpui::size(px(900.), px(400.)));
    cx.run_until_parked_with_frame();
    let rows = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        (0..layout.row_count())
            .map(|row| layout.row_range(row))
            .collect::<Vec<_>>()
    });
    assert!(rows.len() > 1 && rows[0].end < rows[1].len(), "{rows:?}");
    let caret =
        |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |e, _| e.selected_range().start);
    for (up, down) in [("g k", "g j"), ("up", "down")] {
        cx.simulate_keystrokes("escape");
        let at = rows[1].end - 1;
        editor.update(cx, |e, cx| e.select_range(at..at, cx));
        cx.simulate_keystrokes(up);
        assert_eq!(caret(cx), rows[0].end - 1, "{up}");
        cx.simulate_keystrokes(down);
        assert_eq!(caret(cx), at, "{down}");
    }
}

#[gpui::test]
fn vim_types_the_host_s_text_after_the_caret_s_character(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("hello", cx);
    let cx = &mut cx;
    for keys in ["escape $", "escape v $"] {
        cx.simulate_keystrokes(keys);
        editor.update_in(cx, |e, window, cx| {
            e.start_typing(cx);
            e.paste_text("!", window, cx);
        });
    }
    assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), "hello!!");
}

#[gpui::test]
fn vim_inserts_go_on_with_lists(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("- one", cx);
    let cx = &mut cx;
    editor.update(cx, |e, _| e.continue_lists());
    let text = |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |e, _| e.text().to_owned());
    cx.simulate_keystrokes("escape shift-a shift-enter");
    cx.simulate_input("two");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(cx), "- one\n- two");
    // The new line and its marker are part of the insert.
    cx.simulate_keystrokes("u");
    assert_eq!(text(cx), "- one");
    cx.simulate_keystrokes(".");
    assert_eq!(text(cx), "- one\n- two");
}

#[gpui::test]
fn vim_enter_for_a_waiting_command_isnt_a_motion(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("hello world jj", cx);
    let cx = &mut cx;
    let text = |cx: &mut gpui::VisualTestContext| editor.read_with(cx, |e, _| e.text().to_owned());
    cx.simulate_keystrokes("escape 0 v e r enter");
    assert_eq!(text(cx), "\n world jj");
    assert_eq!(
        editor.read_with(cx, |e, _| e.vim_mode()),
        Some(VimMode::Normal)
    );
    cx.simulate_keystrokes("u 0 v f enter d");
    assert_eq!(text(cx), "ello world jj");
}

#[gpui::test]
fn vim_types_the_host_s_text_after_a_backward_selection(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("hello world\nend", cx);
    let cx = &mut cx;
    for (keys, after) in [
        ("escape 0 $ v b", "hello world!\nend"),
        ("escape g g shift-v j k", "hello world!!\nend"),
    ] {
        cx.simulate_keystrokes(keys);
        editor.update_in(cx, |e, window, cx| {
            e.start_typing(cx);
            e.paste_text("!", window, cx);
        });
        assert_eq!(
            editor.read_with(cx, |e, _| e.text().to_owned()),
            after,
            "{keys}"
        );
    }
}

#[gpui::test]
fn vim_pastes_the_clipboard_after_a_line_s_last_character(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("hello\n\nx", cx);
    let cx = &mut cx;
    for (keys, after, caret) in [
        ("escape 0 $", "helloXX\n\nx", 6),
        ("u 0 l", "hXXello\n\nx", 3),
        ("u g g j", "hello\nXX\nx", 7),
    ] {
        cx.simulate_keystrokes(keys);
        editor.update_in(cx, |e, window, cx| e.paste_text("XX", window, cx));
        let state = editor.read_with(cx, |e, _| {
            let caret = e.selected_range().start;
            (e.text().to_owned(), caret, e.vim_mode())
        });
        let expected = (after.to_owned(), caret, Some(VimMode::Normal));
        assert_eq!(state, expected, "{keys}");
    }
}

#[gpui::test]
fn vim_undoes_a_recalled_text_apart_from_what_was_typed(cx: &mut gpui::TestAppContext) {
    let (editor, mut cx) = vim_editor("fix", cx);
    let cx = &mut cx;
    cx.simulate_keystrokes("escape shift-a");
    cx.simulate_input(" the bug");
    for recalled in ["newest", "older"] {
        editor.update(cx, |e, cx| e.replace_all(recalled, cx));
    }
    cx.simulate_input("!");
    cx.simulate_keystrokes("escape");
    for text in ["older", "newest", "fix the bug", "fix"] {
        cx.simulate_keystrokes("u");
        assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), text);
    }
}

#[test]
fn vim_reads_alt_as_each_platform_reports_it() {
    let chars = |key: &'static str, macos| vim_chars(&gpui::Keystroke::parse(key).unwrap(), macos);
    // A German layout's `[`: Option on macOS, AltGr on Windows.
    assert_eq!(chars("alt-5->[", true), Some(('[', '[')));
    assert_eq!(chars("ctrl-alt-8->[", false), Some(('[', '[')));
    // Alt with a letter is a shortcut elsewhere, whatever gpui says.
    assert_eq!(chars("alt-x->x", false), None);
    assert_eq!(chars("ctrl-alt-x", false), None);
    assert_eq!(chars("ctrl-x->x", false), None);
}
