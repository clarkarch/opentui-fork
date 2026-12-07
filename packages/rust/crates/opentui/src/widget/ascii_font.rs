//! An ASCII banner font widget, ported from Core's `AsciiFontRenderable`.
//!
//! [`AsciiFont`] renders its text with a [`Font`] into a buffer of cells and shows them where the widget is laid out.
//! The buffer is exactly the measured text size, or the size [`AsciiFont::size`] sets, and it is rebuilt only when the
//! text, font, colours, background, selection, or size changes.
//!
//! Selection is the widget's own: the app hands it the drag rectangle, which it turns into a character range started at
//! the character under the press and extended to the character under the pointer, so a release keeps the last range. The
//! range is stored as the two character indices, whichever order the drag came in, and read back sorted. A selection
//! only shows once [`AsciiFont::selection_colors`] sets a colour, as Core's does.
//!
//! Glyph rows are cut to the widget: a glyph that starts past the right edge ends the draw, and one that starts left of
//! it is clipped.

use super::{Behavior, Element, SelectionUpdate, build, handle};
use crate::app::App;
use crate::error::Result;
use crate::fonts::Font;
use crate::layout::{LayoutProperty, Length};
use crate::native::{Buffer, Hooks, MousePointer, NodeKind, SelectionColors};
use crate::style::{Color, Style};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The characters `text` starts at, one entry per character plus the leading 0. Core's `getCharacterPositions`.
///
/// Entry `index` is where character `index` starts, and the last entry is the text's width, so a position past the
/// text is the end.
pub fn character_positions(text: &str, font: Font) -> Vec<u32> {
    let cells = font.cells(text);
    let mut positions = Vec::with_capacity(cells.len() + 1);
    let mut x = 0;
    positions.push(0);
    for (index, (character, _)) in cells.iter().enumerate() {
        if index > 0 {
            x += font.letterspace_size();
        }
        x += font.glyph_width(*character);
        positions.push(x);
    }
    positions
}

/// The character index `x` points at in `text` drawn with `font`, clamped to the text. Core's
/// `coordinateToCharacterIndex`.
///
/// Left of the text is the first character, and a position past the end is the text's length. Inside a glyph, x left of
/// its middle is the glyph and x from its middle on is the next character.
pub fn coordinate_to_character_index(x: i32, text: &str, font: Font) -> usize {
    let positions = character_positions(text, font);
    let x = i64::from(x);

    if x < 0 {
        return 0;
    }
    for (index, pair) in positions.windows(2).enumerate() {
        let (Some(&current), Some(&next)) = (pair.first(), pair.get(1)) else { continue };
        let (current, next) = (i64::from(current), i64::from(next));
        if x >= current && x < next {
            let midpoint = current + (next - current) / 2;
            return if x < midpoint { index } else { index + 1 };
        }
    }
    if positions.last().is_some_and(|last| x >= i64::from(*last)) {
        return font.cells(text).len();
    }
    0
}

/// Everything the buffer is built from, so setting an equal value again rebuilds nothing.
#[derive(PartialEq)]
struct Signature {
    text: String,
    font: Font,
    colors: Vec<Color>,
    background: Color,
    selection: Option<(usize, usize)>,
    selection_colors: SelectionColors,
    size: (u32, u32),
}

pub(crate) struct AsciiFontInner {
    element: Element,
    text: RefCell<String>,
    font: Cell<Font>,
    colors: RefCell<Vec<Color>>,
    background: Cell<Color>,
    /// The two ends of the character range as the drag set them, lowest first only when read.
    selection: Cell<Option<(usize, usize)>>,
    selection_colors: Cell<SelectionColors>,
    selectable: Cell<bool>,
    /// An explicit size, overriding the measured text size.
    size: Cell<Option<(u32, u32)>>,
    buffer: RefCell<Option<Buffer>>,
    /// The signature the buffer holds.
    drawn: RefCell<Option<Signature>>,
}

impl AsciiFontInner {
    /// The text.
    fn content(&self) -> String {
        self.text.borrow().clone()
    }

    fn report<T>(&self, result: Result<T>) -> Option<T> {
        match self.element.app() {
            Some(app) => app.report(result),
            None => result.ok(),
        }
    }

    fn redraw(&self) {
        self.element.app().inspect(App::request_redraw);
    }

    /// The widget's size: the explicit one, or the measured text with at least one cell per axis.
    fn widget_size(&self) -> (u32, u32) {
        self.size.get().unwrap_or_else(|| {
            let (width, height) = self.font.get().measure(&self.content());
            (width.max(1), height.max(1))
        })
    }

    fn signature(&self) -> Signature {
        Signature {
            text: self.content(),
            font: self.font.get(),
            colors: self.colors.borrow().clone(),
            background: self.background.get(),
            selection: self.selection.get(),
            selection_colors: self.selection_colors.get(),
            size: self.widget_size(),
        }
    }

    /// Lays the widget out at its size, which following a text or font change is the new measured one.
    fn apply_size(&self) {
        let (width, height) = self.widget_size();
        self.element.set_layout(LayoutProperty::Width(Length::Cells(width as f32)));
        self.element.set_layout(LayoutProperty::Height(Length::Cells(height as f32)));
    }

    /// The buffer at the size, made or resized as needed.
    fn buffer_for(&self, (width, height): (u32, u32)) -> Option<Buffer> {
        if let Some(buffer) = self.buffer.borrow().clone() {
            if buffer.size() == (width, height) {
                return Some(buffer);
            }
            self.report(buffer.resize(width, height))?;
            return Some(buffer);
        }

        let app = self.element.app()?;
        let buffer = app.report(Buffer::with_alpha(app.session().context(), width, height, app.width_method()))?;
        *self.buffer.borrow_mut() = Some(buffer.clone());
        Some(buffer)
    }

    /// Rebuilds the buffer when its signature changed, and schedules a frame.
    fn redraw_buffer(&self) {
        let signature = self.signature();
        if self.drawn.borrow().as_ref() == Some(&signature) {
            return;
        }

        // A failed draw is retried on the next paint instead of being remembered as drawn.
        if !self.render(&signature) {
            return;
        }
        *self.drawn.borrow_mut() = Some(signature);
        self.redraw();
    }

    /// The sorted selection ends, or `None` without a selection.
    fn selected(&self) -> Option<(usize, usize)> {
        self.selection.get().map(|(anchor, focus)| (anchor.min(focus), anchor.max(focus)))
    }

    /// The selected characters.
    fn selection_text(&self) -> String {
        let Some((low, high)) = self.selected() else { return String::new() };
        let cells = self.font.get().cells(&self.content());
        let high = high.min(cells.len().saturating_sub(1));
        cells
            .get(low..=high)
            .map(|selected| selected.iter().map(|(character, _)| character).collect())
            .unwrap_or_default()
    }

    /// Paints the signature into the buffer: the background, then the glyphs cut to the size. Returns whether every cell
    /// drew.
    fn render(&self, signature: &Signature) -> bool {
        let (width, height) = signature.size;
        let Some(buffer) = self.buffer_for(signature.size) else { return false };
        if self.report(buffer.clear(signature.background)).is_none() {
            return false;
        }

        let font = signature.font;
        let selection = signature.selection.map(|(anchor, focus)| (anchor.min(focus), anchor.max(focus)));
        let highlights = signature.selection_colors.fg.is_some() || signature.selection_colors.bg.is_some();
        let cells = font.cells(&signature.text);
        let mut x = 0i32;

        for (index, (character, color_index)) in cells.iter().enumerate() {
            let character_width = font.glyph_width(*character);
            let Some(glyph) = font.glyph(*character).or_else(|| font.space()) else { continue };
            if x >= width as i32 {
                break;
            }
            if x + character_width as i32 <= 0 {
                x += character_width as i32 + font.letterspace_size() as i32;
                continue;
            }

            let highlighted = selection.filter(|_| highlights).filter(|&(low, high)| index >= low && index <= high);

            for (row, line) in glyph.iter().enumerate() {
                let y = row as i32;
                if y >= height as i32 {
                    break;
                }
                let mut segment_x = x;
                for (run, run_index) in font.segments(line) {
                    // A tagged text run picks the colour; the glyph's own tag only speaks while the run is untagged.
                    let color = if *color_index == 0 { run_index } else { *color_index };
                    let run_color = signature.colors.get(color).or_else(|| signature.colors.first());
                    let run_color = run_color.copied().unwrap_or(Color::WHITE);
                    let style = match highlighted {
                        Some(_) => Style::new()
                            .fg(signature.selection_colors.fg.unwrap_or(run_color))
                            .bg(signature.selection_colors.bg.unwrap_or(signature.background)),
                        None => Style::new().fg(run_color).bg(signature.background),
                    };

                    for (offset, glyph_character) in run.chars().enumerate() {
                        let cell = segment_x + offset as i32;
                        if glyph_character == ' ' || cell < 0 || cell >= width as i32 {
                            continue;
                        }
                        if self.report(buffer.cell(cell, y, glyph_character, style)).is_none() {
                            return false;
                        }
                    }
                    segment_x += run.chars().count() as i32;
                }
            }

            x += character_width as i32;
            if index + 1 < cells.len() {
                x += font.letterspace_size() as i32;
            }
        }

        true
    }

    /// The character index a local cell points at, clamped to the text as Core's selection does: above the text is its
    /// start, below it its end.
    fn index_at(&self, (x, y): (i32, i32)) -> usize {
        let (_, height) = self.widget_size();
        if y < 0 {
            return 0;
        }
        if y >= height as i32 {
            return self.font.get().cells(&self.content()).len();
        }
        coordinate_to_character_index(x, &self.content(), self.font.get())
    }
}

impl Behavior for AsciiFontInner {
    fn element(&self) -> &Element {
        &self.element
    }

    fn resized(&self, _cx: &mut crate::app::Cx<'_>, _width: u32, _height: u32) {
        if self.size.get().is_none() {
            self.redraw_buffer();
        }
    }

    fn paint(&self, painter: &mut super::Painter<'_>) {
        self.redraw_buffer();
        if let Some(buffer) = self.buffer.borrow().as_ref() {
            painter.draw_buffer(buffer, 0, 0);
        }
    }

    fn selectable(&self) -> bool {
        self.selectable.get()
    }

    fn starts_selection(&self, x: i32, y: i32) -> bool {
        let rect = self.element.rect();
        let local = (x - rect.screen_x.trunc() as i32, y - rect.screen_y.trunc() as i32);
        let (width, height) = self.widget_size();
        local.0 >= 0 && local.0 < width as i32 && local.1 >= 0 && local.1 < height as i32
    }

    fn select(&self, update: Option<&SelectionUpdate>) -> bool {
        let Some(update) = update else {
            let cleared = self.selection.replace(None).is_some();
            if cleared {
                self.redraw_buffer();
            }
            return false;
        };

        let (anchor, focus) = update.local(&self.element);
        let focus = self.index_at(focus);
        // A new selection anchors at the press; a drag keeps the anchor it started with.
        let anchor = match (update.start, self.selection.get()) {
            (false, Some((anchor, _))) => anchor,
            _ => self.index_at(anchor),
        };
        if self.selection.replace(Some((anchor, focus))) == Some((anchor, focus)) {
            return true;
        }
        self.redraw_buffer();
        anchor != focus
    }

    fn selected_text(&self) -> Option<String> {
        Some(self.selection_text()).filter(|text| !text.is_empty())
    }
}

/// Banner text drawn with one of the [`Font`]s, cell for cell as Core's `ASCIIFontRenderable`.
///
/// The widget is the size of its measured text, or the size [`Self::size`] sets, and takes its colours from
/// [`Self::colors`]. Text may carry `<c1>`…`<cN>` runs; a run draws nothing itself and picks the colour at its 1-based
/// index, and where a run is untagged the glyph's own tag speaks. An index past the slice falls back to the first
/// colour.
///
/// Dragging over the widget selects characters, which [`Self::selected_text`] returns and [`Self::selection_colors`]
/// paints. Selection is on by default; [`Self::selectable`] turns it off.
///
/// ```no_run
/// use opentui::fonts::Font;
/// use opentui::prelude::*;
/// use opentui::widget::AsciiFont;
///
/// # let app = App::new(AppOptions::default())?;
/// let banner = AsciiFont::new(&app, Font::TINY).set_text("<c1>Open</c1><c2>UI</c2>").colors(&[Color::CYAN, Color::BLUE]);
/// app.root().add(&banner);
/// # Ok::<(), opentui::Error>(())
/// ```
#[derive(Clone)]
pub struct AsciiFont(Rc<AsciiFontInner>);

handle!(AsciiFont, AsciiFontInner);

impl AsciiFont {
    /// Blank text in `font`, in the theme's foreground on a transparent background.
    pub fn new(app: &App, font: Font) -> Self {
        let widget = Self(build(app, NodeKind::Custom, |element| AsciiFontInner {
            element,
            text: RefCell::new(String::new()),
            font: Cell::new(font),
            colors: RefCell::new(Vec::new()),
            background: Cell::new(Color::TRANSPARENT),
            selection: Cell::new(None),
            selection_colors: Cell::default(),
            selectable: Cell::new(true),
            size: Cell::new(None),
            buffer: RefCell::new(None),
            drawn: RefCell::new(None),
        }));
        *widget.0.colors.borrow_mut() = vec![app.theme().foreground];
        widget.0.element.add_hooks(Hooks::RESIZE | Hooks::RENDER_SELF);
        widget.0.element.pointer.set(Some(MousePointer::TEXT));
        widget.0.apply_size();
        widget
    }

    /// Replaces the text. `<cN>` colour runs draw nothing and select a colour; lowercase characters reach their
    /// uppercase glyph.
    pub fn set_text(&self, text: &str) -> Self {
        *self.0.text.borrow_mut() = text.to_owned();
        self.0.apply_size();
        self.0.redraw();
        self.clone()
    }

    /// The text.
    pub fn text(&self) -> String {
        self.0.content()
    }

    /// Replaces the font, and resizes the widget to the new measured text.
    pub fn set_font(&self, font: Font) -> Self {
        self.0.font.set(font);
        self.0.apply_size();
        self.0.redraw();
        self.clone()
    }

    /// The font.
    pub fn font(&self) -> Font {
        self.0.font.get()
    }

    /// The colours glyph runs tag, by 0-based index. An index past the slice uses index 0, and no colour at all is
    /// white.
    pub fn colors(&self, colors: &[Color]) -> Self {
        *self.0.colors.borrow_mut() = colors.to_vec();
        self.0.redraw();
        self.clone()
    }

    /// The colour behind the glyphs.
    pub fn background(&self, color: Color) -> Self {
        self.0.background.set(color);
        self.0.redraw();
        self.clone()
    }

    /// The widget's size in cells, overriding the measured text size. Zero becomes one cell.
    pub fn size(&self, width: u32, height: u32) -> Self {
        self.0.size.set(Some((width.max(1), height.max(1))));
        self.0.apply_size();
        self.0.redraw();
        self.clone()
    }

    /// Whether dragging over the widget selects characters. On by default.
    pub fn selectable(&self, selectable: bool) -> Self {
        self.0.selectable.set(selectable);
        self.clone()
    }

    /// The colours selected cells take. Without either colour, a selection is not painted.
    pub fn selection_colors(&self, colors: SelectionColors) -> Self {
        self.0.selection_colors.set(colors);
        self.0.redraw();
        self.clone()
    }

    /// The selected characters, or an empty string.
    pub fn selected_text(&self) -> String {
        self.0.selection_text()
    }
}
