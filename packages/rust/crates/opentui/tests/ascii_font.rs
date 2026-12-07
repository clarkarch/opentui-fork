//! The ASCII font widget: measure, render, colour runs, truncation, and the local selection.

use opentui::fonts::Font;
use opentui::native::SelectionColors;
use opentui::prelude::*;
use opentui::style::Color;
use opentui::testing::TestApp;
use opentui::widget::{AsciiFont, coordinate_to_character_index};

/// The frame's rows, without trailing spaces.
fn rows(app: &TestApp) -> Vec<String> {
    let capture = app.render();
    (0..capture.height).map(|y| capture.row(y).trim_end().to_owned()).collect()
}

#[test]
fn lowercase_renders_like_uppercase_and_an_unknown_character_like_a_space() {
    let lower = TestApp::new(20, 4);
    lower.root().add(&AsciiFont::new(lower.app(), Font::TINY).set_text("ab"));
    let upper = TestApp::new(20, 4);
    upper.root().add(&AsciiFont::new(upper.app(), Font::TINY).set_text("AB"));
    assert_eq!(rows(&lower), rows(&upper));

    let unknown = TestApp::new(20, 4);
    unknown.root().add(&AsciiFont::new(unknown.app(), Font::TINY).set_text("~"));
    let space = TestApp::new(20, 4);
    space.root().add(&AsciiFont::new(space.app(), Font::TINY).set_text(" "));
    assert_eq!(rows(&unknown), rows(&space));
}

#[test]
fn tags_set_the_colour_without_drawing() {
    let tagged = TestApp::new(20, 4);
    tagged.root().add(&AsciiFont::new(tagged.app(), Font::TINY).set_text("<c1>AB</c1>").colors(&[Color::RED]));
    let plain = TestApp::new(20, 4);
    plain.root().add(&AsciiFont::new(plain.app(), Font::TINY).set_text("AB").colors(&[Color::RED]));
    assert_eq!(rows(&tagged), rows(&plain));
    assert_eq!(Font::TINY.measure("<c1>AB</c1>"), Font::TINY.measure("AB"));
}

#[test]
fn a_glyph_paints_cells_and_the_rest_is_background() {
    let app = TestApp::new(20, 4);
    let banner = AsciiFont::new(app.app(), Font::TINY).set_text("AA").background(Color::BLUE);
    app.root().add(&banner);
    let capture = app.render();
    let (width, _) = Font::TINY.measure("AA");
    let painted = (0..width).any(|x| capture.cell(x, 0).is_some_and(|cell| cell.symbol != " "));
    assert!(painted, "{}", capture.row(0));
    // The letterspace cell between the glyphs keeps the background.
    let gap = Font::TINY.measure("A").0;
    assert_eq!(capture.cell(gap, 0).map(|cell| cell.bg), Some(Color::BLUE));
}

#[test]
fn colour_runs_take_their_index_and_fall_back_to_the_first() {
    let app = TestApp::new(20, 4);
    let banner = AsciiFont::new(app.app(), Font::TINY).set_text("<c1>A</c1><c2>B</c2>").colors(&[Color::RED]);
    app.root().add(&banner);
    let capture = app.render();
    let fg_at = |x: u32| capture.cell(x, 0).map(|cell| cell.fg);
    // The first glyph is red; the second asks for index 1, past the single colour, and falls back to red as well.
    let (first_width, _) = Font::TINY.measure("A");
    assert!(fg_at(0).is_some_and(|fg| fg == Color::RED));
    let second = (0..first_width).find(|&x| capture.cell(x, 0).is_some_and(|cell| cell.symbol != " "));
    assert!(second.is_some());
    assert!(fg_at(first_width + 1).is_some_and(|fg| fg == Color::RED));
}

#[test]
fn a_position_inside_a_glyph_maps_to_its_character() {
    let (first, _) = Font::TINY.measure("A");
    let (second, _) = Font::TINY.measure("AB");
    assert_eq!(coordinate_to_character_index(-3, "AB", Font::TINY), 0);
    assert_eq!(coordinate_to_character_index(0, "AB", Font::TINY), 0);
    assert_eq!(coordinate_to_character_index(1, "AB", Font::TINY), 1);
    assert_eq!(coordinate_to_character_index(i32::try_from(first).unwrap(), "AB", Font::TINY), 1);
    assert_eq!(coordinate_to_character_index(i32::try_from(second + 5).unwrap(), "AB", Font::TINY), 2);
}

#[test]
fn a_drag_selects_the_characters_under_it() {
    let app = TestApp::new(40, 4);
    let banner = AsciiFont::new(app.app(), Font::TINY)
        .set_text("AB")
        .selection_colors(SelectionColors { fg: Some(Color::BLACK), bg: Some(Color::WHITE) });
    app.root().add(&banner);
    // A drag hit-tests the last frame.
    app.render();
    app.drag((0, 0), (u16::try_from(Font::TINY.measure("A").0).unwrap_or(u16::MAX), 0));
    assert_eq!(app.app().selected_text().as_deref(), Some("AB"));
    assert_eq!(banner.selected_text(), "AB");
    // The selected cells take the selection colours.
    let capture = app.render();
    assert_eq!(capture.cell(0, 0).map(|cell| cell.bg), Some(Color::WHITE));
}

#[test]
fn text_past_an_explicit_width_is_cut_off() {
    let app = TestApp::new(20, 4);
    let banner = AsciiFont::new(app.app(), Font::TINY).set_text("AB").size(2, 2);
    app.root().add(&banner);
    let capture = app.render();
    // The second glyph starts past the two cells, so only the first glyph's first cells show.
    assert_eq!(capture.row(0).trim_end().chars().count(), 2);
    assert_eq!(banner.text(), "AB");
}

#[test]
fn changing_the_font_changes_the_height() {
    let app = TestApp::new(40, 20);
    let banner = AsciiFont::new(app.app(), Font::TINY).set_text("A");
    app.root().add(&banner);
    let tiny = app.render();
    let tiny_rows = (0..tiny.height).filter(|&y| !tiny.row(y).trim().is_empty()).count();
    banner.set_font(Font::BLOCK);
    let block = app.render();
    let block_rows = (0..block.height).filter(|&y| !block.row(y).trim().is_empty()).count();
    assert!(block_rows > tiny_rows, "{block_rows} is not above {tiny_rows}");
}
