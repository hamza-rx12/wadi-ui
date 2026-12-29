//! A keyboard with a few keys, two Latin layouts and an Arabic one. Real keymaps are written in the same
//! way, but have thousands of lines.

#![allow(dead_code)]

/// Keys as Wayland counts them.
pub const ESCAPE: u32 = 1;
pub const ONE: u32 = 2;
pub const BACKSPACE: u32 = 14;
pub const TAB: u32 = 15;
pub const E: u32 = 18;
pub const ENTER: u32 = 28;
pub const CTRL: u32 = 29;
pub const A: u32 = 30;
/// The accent for the letter after it.
pub const ACUTE: u32 = 40;
pub const SHIFT: u32 = 42;
pub const C: u32 = 46;
pub const V: u32 = 47;
pub const N: u32 = 49;
pub const SPACE: u32 = 57;
pub const F2: u32 = 60;
pub const HOME: u32 = 102;
pub const UP: u32 = 103;
pub const LEFT: u32 = 105;
pub const RIGHT: u32 = 106;
pub const END: u32 = 107;
pub const DOWN: u32 = 108;

pub const SHIFT_MASK: u32 = 1;
pub const CTRL_MASK: u32 = 4;

pub const KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "test" {
    minimum = 8;
    maximum = 255;
    <ESC> = 9; <AE01> = 10; <TAB> = 23; <RTRN> = 36; <LCTL> = 37; <LFSH> = 50;
    <AB06> = 57; <SPCE> = 65; <FK02> = 68; <LEFT> = 113; <RGHT> = 114;
    <BKSP> = 22; <AD03> = 26; <AC01> = 38; <AC11> = 48; <AB03> = 54; <AB04> = 55;
    <HOME> = 110; <UP> = 111; <END> = 115; <DOWN> = 116;
};
xkb_types "test" {
    type "ONE_LEVEL" { modifiers = none; level_name[1] = "Any"; };
    type "TWO_LEVEL" {
        modifiers = Shift;
        map[Shift] = 2;
        level_name[1] = "Base";
        level_name[2] = "Shift";
    };
};
xkb_compatibility "test" {
    interpret Any + AnyOf(all) { action = SetMods(modifiers = modMapMods, clearLocks); };
};
xkb_symbols "test" {
    name[1] = "Latin";
    name[2] = "Arabic";
    name[3] = "Another Latin one";
    key <ESC> { type = "ONE_LEVEL", [ Escape ] };
    key <AE01> { type = "TWO_LEVEL", [ 1, exclam ], [ Arabic_1, exclam ] };
    key <TAB> { type = "TWO_LEVEL", [ Tab, ISO_Left_Tab ] };
    key <RTRN> { type = "ONE_LEVEL", [ Return ] };
    key <LCTL> { type = "ONE_LEVEL", repeat = no, [ Control_L ] };
    key <LFSH> { type = "ONE_LEVEL", repeat = no, [ Shift_L ] };
    key <AB06> { type = "TWO_LEVEL", [ n, N ], [ Arabic_alefmaksura, Arabic_maddaonalef ], [ b, B ] };
    key <BKSP> { type = "ONE_LEVEL", [ BackSpace ] };
    key <AD03> { type = "TWO_LEVEL", [ e, E ] };
    key <AC01> { type = "TWO_LEVEL", [ a, A ] };
    key <AC11> { type = "ONE_LEVEL", [ dead_acute ] };
    key <AB03> { type = "TWO_LEVEL", [ c, C ] };
    key <AB04> { type = "TWO_LEVEL", [ v, V ] };
    key <SPCE> { type = "ONE_LEVEL", [ space ] };
    key <FK02> { type = "ONE_LEVEL", [ F2 ] };
    key <LEFT> { type = "ONE_LEVEL", [ Left ] };
    key <RGHT> { type = "ONE_LEVEL", [ Right ] };
    key <HOME> { type = "ONE_LEVEL", [ Home ] };
    key <UP> { type = "ONE_LEVEL", [ Up ] };
    key <END> { type = "ONE_LEVEL", [ End ] };
    key <DOWN> { type = "ONE_LEVEL", [ Down ] };
    modifier_map Shift { <LFSH> };
    modifier_map Control { <LCTL> };
};
};
"#;
