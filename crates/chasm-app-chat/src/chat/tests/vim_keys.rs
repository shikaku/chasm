//! The composer with `composer.vim_mode`, as Claude Code's prompt
//! does each of these.

use chasm_editor::VimMode;

use super::*;

/// [`asked`] with Vim keys, in Insert mode.
fn vim(
    cx: &mut TestAppContext,
    live: chasm_protocol::LiveSnapshot,
) -> (Entity<ChatView>, VisualTestContext) {
    let (chat, mut cx) = asked(cx, live);
    cx.update(|_, cx| cx.set_global(crate::keymap::VimPrompts(true)));
    cx.run_until_parked_with_frame();
    (chat, cx)
}

fn mode(chat: &Entity<ChatView>, cx: &mut VisualTestContext) -> VimMode {
    chat.read_with(cx, |chat, cx| chat.editor.read(cx).vim_mode().unwrap())
}

#[gpui::test]
fn enter_sends_from_normal_mode_which_stays(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, live(1, ""));
    let cx = &mut cx;
    assert!(cx.debug_bounds("vim-mode").is_some(), "says INSERT");
    cx.simulate_input("one two");
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("vim-mode").is_none(), "Normal says nothing");
    cx.simulate_keystrokes("b x");
    assert_eq!(text(&chat, cx), "one wo");
    // In Visual mode Enter goes down a line instead.
    cx.simulate_keystrokes("v enter");
    assert!(sends(cx).is_empty());
    assert_eq!(mode(&chat, cx), VimMode::Visual);
    cx.simulate_keystrokes("escape enter");
    assert_eq!(sends(cx), ["one wo"]);
    assert_eq!(text(&chat, cx), "");
    assert_eq!(mode(&chat, cx), VimMode::Normal);
}

#[gpui::test]
fn esc_leaves_the_menu_then_insert_mode_then_stops(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, running_live());
    let cx = &mut cx;
    cx.simulate_input("/");
    assert!(chat.read_with(cx, |c, _| c.completing.showing()));
    cx.simulate_keystrokes("escape");
    assert!(!chat.read_with(cx, |c, _| c.completing.showing()));
    assert_eq!(mode(&chat, cx), VimMode::Insert);
    cx.simulate_keystrokes("escape");
    assert_eq!(mode(&chat, cx), VimMode::Normal);
    // Moving over the command opens no menu.
    cx.simulate_keystrokes("$ 0");
    assert!(!chat.read_with(cx, |c, _| c.completing.showing()));
    // A half-typed command goes before the turn does.
    cx.simulate_keystrokes("d escape");
    assert!(!interrupting(cx));
    cx.simulate_keystrokes("escape");
    assert!(interrupting(cx));
}

#[gpui::test]
fn j_and_k_go_on_to_other_prompts_at_the_edges(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, commanding());
    let cx = &mut cx;
    cx.simulate_input("draft");
    cx.simulate_keystrokes("escape k");
    list_prompts(&chat, &["newest", "older\nsecond line"], cx);
    assert_eq!(text(&chat, cx), "newest");
    cx.simulate_keystrokes("k");
    assert_eq!(text(&chat, cx), "older\nsecond line");
    // Down its lines first.
    cx.simulate_keystrokes("j");
    assert_eq!(text(&chat, cx), "older\nsecond line");
    cx.simulate_keystrokes("j j");
    assert_eq!(text(&chat, cx), "draft");
    assert_eq!(mode(&chat, cx), VimMode::Normal);
    // With an operator they stay in the text.
    cx.simulate_keystrokes("d k");
    assert_eq!(text(&chat, cx), "draft");
}

#[gpui::test]
fn typing_in_the_transcript_types_in_insert_mode(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, live(1, "hello"));
    let cx = &mut cx;
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        let focus = chat.read(cx).selection.focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.run_until_parked_with_frame();
    cx.simulate_input("x");
    assert_eq!(text(&chat, cx), "hellox");
    assert_eq!(mode(&chat, cx), VimMode::Insert);
}

#[gpui::test]
fn a_mention_is_one_character_and_stays_whole(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, commanding());
    let cx = &mut cx;
    let _dir = in_files(&chat, &["notes.md"], cx);
    cx.simulate_input("see @notes.md now");
    cx.simulate_keystrokes("escape 0 w");
    assert_eq!(editor_chips(&chat, cx).len(), 1);
    assert_eq!(caret(&chat, cx), 4);
    cx.simulate_keystrokes("l");
    assert_eq!(caret(&chat, cx), 13, "past the mention");
    cx.simulate_keystrokes("h x");
    assert_eq!(text(&chat, cx), "see  now");
    cx.simulate_keystrokes("shift-p");
    assert_eq!(text(&chat, cx), "see @notes.md now");
    assert_eq!(editor_chips(&chat, cx).len(), 1);
    assert_eq!(caret(&chat, cx), 4);
}

#[gpui::test]
fn what_the_app_puts_in_goes_after_the_caret_s_character(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, live(1, ""));
    let cx = &mut cx;
    cx.simulate_input("hello");
    cx.simulate_keystrokes("escape");
    chat.update_in(cx, |chat, window, cx| {
        let paths = ExternalPaths(vec!["/tmp/notes.txt".into()].into());
        chat.drop_files(&paths, window, cx);
    });
    cx.run_until_parked_with_frame();
    assert_eq!(text(&chat, cx), "hello @/tmp/notes.txt ");
    assert_eq!(mode(&chat, cx), VimMode::Insert);

    // Over no selected text either.
    cx.simulate_keystrokes("escape 0 v e");
    chat.update_in(cx, |chat, window, cx| {
        chat.insert_mention("@/tmp/b.txt".into(), window, cx);
    });
    cx.run_until_parked_with_frame();
    assert_eq!(text(&chat, cx), "hello @/tmp/b.txt @/tmp/notes.txt ");
}

#[gpui::test]
fn ctrl_bracket_twice_is_esc_twice(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, running_live());
    let cx = &mut cx;
    cx.simulate_input("    foo");
    cx.simulate_keystrokes("ctrl-[");
    assert_eq!(mode(&chat, cx), VimMode::Normal);
    assert!(!interrupting(cx));
    cx.simulate_keystrokes("ctrl-[");
    assert!(interrupting(cx));
    assert_eq!(text(&chat, cx), "    foo");
}

#[gpui::test]
fn the_mode_shows_beside_a_hint(cx: &mut TestAppContext) {
    let (_chat, mut cx) = vim(cx, running_live());
    let cx = &mut cx;
    let left = |cx: &mut VisualTestContext| cx.debug_bounds("vim-mode").map(|b| b.left());
    let alone = left(cx).expect("INSERT over an empty draft");
    // With a draft over a running turn, the foot says how to queue it.
    cx.simulate_input("next");
    cx.run_until_parked_with_frame();
    let beside = left(cx).expect("INSERT beside the hint");
    assert!(beside < alone, "the hint made it move over");
}

#[gpui::test]
fn turning_vim_mode_off_types_again(cx: &mut TestAppContext) {
    let (chat, mut cx) = vim(cx, live(1, ""));
    let cx = &mut cx;
    cx.simulate_input("ab");
    cx.simulate_keystrokes("escape");
    // Only the setting changes: nothing redraws the chat for it.
    cx.update(|_, cx| cx.set_global(crate::keymap::VimPrompts(false)));
    cx.simulate_input("x");
    assert_eq!(text(&chat, cx), "axb");
    cx.update(|_, cx| cx.set_global(crate::keymap::VimPrompts(true)));
    assert_eq!(mode(&chat, cx), VimMode::Insert);
}
