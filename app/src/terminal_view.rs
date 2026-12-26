//! Shows the terminal: in its tab, in a split, or in place of the ideas.

use rune::{Cx, Drag, El, Phase, Tx, el};

use crate::state::App;
use crate::terminal::{KEY, PADDING, Screen, background};

/// All that is drawn anew when a program prints, so nothing else may depend on it.
fn rows(s: &App, _: &mut Cx<App>) -> El {
    s.screen.as_ref().map_or_else(el, Screen::grid)
}

/// Fills what is left of the page. Its size decides the size of the terminal.
pub fn view(s: &App) -> El {
    let screen = s.screen.as_ref();
    let rows = screen.map(|screen| {
        let rows = screen.region(rows);
        rows.on_drag(|s: &mut App, drag: &mut Drag, tx: &mut Tx| {
            let mods = tx.mods();
            let Some(screen) = &mut s.screen else { return };
            if drag.phase == Phase::Down {
                tx.focus(KEY, false);
                tx.clear_text_selection();
                if mods.cmd {
                    if let Some(link) = screen.click_link(drag.x, drag.y) {
                        s.browse_to(link);
                    }
                    return;
                }
            }
            screen.drag(drag, mods);
            screen.build();
        })
        .on_wheel(|s: &mut App, event, _: &mut Tx| {
            if let Some(screen) = &mut s.screen {
                screen.wheel(event);
                screen.build();
            }
            true
        })
    });
    el().key(KEY)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(PADDING)
        .fill(background(s.dark.get()))
        .focusable(true)
        .no_focus_ring()
        .on_layout(|s: &mut App, [_, _, width, height]: [f32; 4]| s.fit_terminal(width, height))
        // Below the rows, which get the mouse.
        .children(screen.and_then(Screen::caret))
        .children(rows)
}
