//! Words the reader marks with a right click: a note (beige), then a mistake (red), then nothing. A word already marked
//! that the mouse has left and come back to is unmarked by the next right click. Kept for the session, across views.
use std::cell::RefCell;
use std::collections::HashMap;

use egui::{Color32, CornerRadius, Pos2, Rect, Response, Ui, vec2};

use super::paint::Slot;

type Loc = (u16, u16, u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Note,
    Mistake,
}

#[derive(Default)]
struct Marks {
    words: HashMap<Loc, Mark>,
    /// The word last right-clicked, and whether the mouse has left it since.
    last: Option<(Loc, bool)>,
}

thread_local! {
    static MARKS: RefCell<Marks> = RefCell::new(Marks::default());
}

impl Marks {
    /// The mouse is over `hovered` (or no word).
    fn hover(&mut self, hovered: Option<Loc>) {
        if let Some((at, left)) = &mut self.last
            && hovered != Some(*at)
        {
            *left = true;
        }
    }

    fn click(&mut self, at: Loc) {
        let came_back = self.last.is_some_and(|(w, left)| w == at && left);
        let next = match self.words.get(&at) {
            Some(_) if came_back => None,
            None => Some(Mark::Note),
            Some(Mark::Note) => Some(Mark::Mistake),
            Some(Mark::Mistake) => None,
        };
        match next {
            Some(m) => self.words.insert(at, m),
            None => self.words.remove(&at),
        };
        self.last = Some((at, false));
    }
}

fn word(words: &[Slot], at: Pos2) -> Option<Loc> {
    words.iter().find(|w| w.0.1 > 0 && w.1.contains(at)).map(|w| w.0)
}

/// Takes this frame's right clicks on the words.
pub fn input(ui: &Ui, pages: &Response, words: &[Slot]) {
    let hovered = pages.hover_pos().and_then(|p| word(words, p));
    let clicked = hovered.filter(|_| ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Secondary)));
    MARKS.with_borrow_mut(|m| {
        m.hover(hovered);
        if let Some(at) = clicked {
            m.click(at);
            ui.ctx().request_repaint();
        }
    });
}

/// The marks of the words on screen, to go under their text (`ui.painter().set` at a place taken before it was drawn).
pub fn shapes(words: &[Slot]) -> Vec<egui::Shape> {
    MARKS.with_borrow(|m| {
        let mut out = Vec::new();
        if m.words.is_empty() {
            return out;
        }
        for (at, rect, ..) in words {
            let Some(mark) = m.words.get(at) else { continue };
            let fill = match mark {
                Mark::Note => Color32::from_rgba_unmultiplied(232, 163, 61, 80),
                Mark::Mistake => Color32::from_rgba_unmultiplied(217, 83, 79, 80),
            };
            let r = Rect::from_center_size(rect.center(), vec2(rect.width() + 4.0, rect.height() * 0.8));
            out.push(egui::Shape::rect_filled(r, CornerRadius::same((r.height() * 0.35) as u8), fill));
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_clicks_go_note_mistake_none_and_a_word_come_back_to_is_unmarked() {
        let (a, b) = ((2, 1, 1), (2, 1, 2));
        let mut m = Marks::default();
        m.click(a);
        assert_eq!(m.words.get(&a), Some(&Mark::Note));
        m.hover(Some(a));
        m.click(a);
        assert_eq!(m.words.get(&a), Some(&Mark::Mistake));
        m.click(a);
        assert_eq!(m.words.get(&a), None, "never left: note, mistake, nothing");
        m.click(a);
        m.hover(Some(b));
        m.hover(Some(a));
        m.click(a);
        assert_eq!(m.words.get(&a), None, "left and came back: unmarked at once");
        m.click(b);
        m.hover(None);
        m.click(a);
        assert_eq!((m.words.get(&a), m.words.get(&b)), (Some(&Mark::Note), Some(&Mark::Note)));
    }
}
