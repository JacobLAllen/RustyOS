//! Abstract desktop input events shared by the evdev reader and the shell.

/// Logical keyboard key with text already resolved for the active modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

/// Modifier state at the moment a key event was produced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// High-level input sent from the Linux evdev reader thread to the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum DesktopInput {
    /// Absolute pointer position normalized to 0..=1 (tablet or touch).
    PointerAbs {
        x: f32,
        y: f32,
    },
    /// Relative pointer movement in display pixels.
    PointerRel {
        dx: f32,
        dy: f32,
    },
    PointerButton {
        button: MouseButton,
        pressed: bool,
    },
    Wheel {
        delta: i32,
    },
    Key {
        key: Key,
        mods: Modifiers,
    },
}
