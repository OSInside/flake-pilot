//
// Copyright (c) 2026 Marcus Schäfer
//
// This file is part of flake-pilot
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
//
//! What the terminal of flake-ctl and the pilots can show
//!
//! The error reports, see report.rs, and the human readable
//! output of flake-ctl decide on color, line drawing characters
//! and width here, in one place
use std::env;
use std::sync::atomic::{AtomicU8, Ordering};

// The color mode, see set_color_mode()
static COLOR_MODE: AtomicU8 = AtomicU8::new(ColorMode::Auto as u8);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColorMode {
    /// Color the output if it is written to a terminal
    Auto,
    /// Always color the output
    Always,
    /// Never color the output
    Never,
}

// Style is the way a part of the output is highlighted if the
// output is colored, see paint()
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Bold,
    Dim,
    Red,
    BoldRed,
    Green,
    Yellow,
    Cyan,
}

impl Style {
    fn code(self) -> &'static str {
        /*!
        ANSI select graphic rendition code of the style
        !*/
        match self {
            Style::Bold => "1",
            Style::Dim => "2",
            Style::Red => "31",
            Style::BoldRed => "1;31",
            Style::Green => "32",
            Style::Yellow => "33",
            Style::Cyan => "36",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    fn fd(self) -> i32 {
        match self {
            Stream::Stdout => libc::STDOUT_FILENO,
            Stream::Stderr => libc::STDERR_FILENO,
        }
    }
}

pub fn set_color_mode(mode: ColorMode) {
    /*!
    Set the color mode of all output, e.g from the --color option
    of flake-ctl. The default is ColorMode::Auto
    !*/
    COLOR_MODE.store(mode as u8, Ordering::Relaxed)
}

pub fn color_mode() -> ColorMode {
    match COLOR_MODE.load(Ordering::Relaxed) {
        mode if mode == ColorMode::Always as u8 => ColorMode::Always,
        mode if mode == ColorMode::Never as u8 => ColorMode::Never,
        _ => ColorMode::Auto,
    }
}

pub fn use_color(mode: ColorMode, is_terminal: bool) -> bool {
    /*!
    Decide if output is colored in the given mode, for an output
    which is a terminal or not

    In auto mode the output is only colored if it is a terminal
    which supports it. The NO_COLOR environment variable, set to
    any value but the empty one, and a TERM of dumb switch color
    off, see https://no-color.org
    !*/
    match mode {
        ColorMode::Always => true,
        ColorMode::Never => false,
        ColorMode::Auto => {
            is_terminal
                && env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
                && ! is_dumb()
        }
    }
}

pub fn is_colored(stream: Stream) -> bool {
    /*!
    Check if the output to the given stream is colored in the
    color mode set, see set_color_mode()
    !*/
    use_color(color_mode(), is_terminal(stream))
}

pub fn paint(color: bool, style: Style, text: &str) -> String {
    /*!
    Highlight the given text in the given style if color is set,
    otherwise the text is provided unchanged
    !*/
    if text.is_empty() || ! color {
        return text.to_string()
    }
    format!("\x1b[{}m{text}\x1b[0m", style.code())
}

pub fn is_terminal(stream: Stream) -> bool {
    unsafe { libc::isatty(stream.fd()) == 1 }
}

pub fn can_draw(stream: Stream) -> bool {
    /*!
    Check if the given stream is a terminal which can show text
    laid out in boxes, trees and tables. A dumb terminal cannot
    !*/
    is_terminal(stream) && ! is_dumb()
}

pub fn use_unicode(stream: Stream) -> bool {
    /*!
    Check if lines are drawn with unicode characters on the given
    stream, which is the case for a terminal in a UTF-8 locale
    !*/
    can_draw(stream) && is_utf8_locale()
}

pub fn width(stream: Stream) -> Option<usize> {
    /*!
    Number of columns of the terminal of the given stream, from
    COLUMNS if the terminal cannot be asked
    !*/
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::ioctl(stream.fd(), libc::TIOCGWINSZ, &mut size)
    };
    if result == 0 && size.ws_col > 0 {
        return Some(size.ws_col as usize)
    }
    env::var("COLUMNS").ok().and_then(|columns| columns.parse().ok())
}

pub fn is_utf8_locale() -> bool {
    /*!
    The locale in effect is the first one set of LC_ALL, LC_CTYPE
    and LANG. Without a locale, e.g in the fresh environment the
    helper starts a pilot in, the terminal is expected to show
    UTF-8
    !*/
    for name in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Ok(locale) = env::var(name) {
            if ! locale.is_empty() {
                let locale = locale.to_lowercase();
                return locale.contains("utf-8") || locale.contains("utf8")
            }
        }
    }
    true
}

fn is_dumb() -> bool {
    env::var("TERM").is_ok_and(|term| term == "dumb")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_use_color() {
        // only this test touches these variables
        env::remove_var("NO_COLOR");
        env::set_var("TERM", "xterm");
        assert!(use_color(ColorMode::Auto, true));
        assert!(! use_color(ColorMode::Auto, false));
        assert!(use_color(ColorMode::Always, false));
        assert!(! use_color(ColorMode::Never, true));
        // the terminal cannot show colors
        env::set_var("TERM", "dumb");
        assert!(! use_color(ColorMode::Auto, true));
        assert!(use_color(ColorMode::Always, true));
        env::set_var("TERM", "xterm");
        // the user does not want colors, an empty value is unset
        env::set_var("NO_COLOR", "1");
        assert!(! use_color(ColorMode::Auto, true));
        assert!(use_color(ColorMode::Always, true));
        env::set_var("NO_COLOR", "");
        assert!(use_color(ColorMode::Auto, true));
        env::remove_var("NO_COLOR");
    }

    #[test]
    fn test_paint() {
        assert_eq!(paint(false, Style::Green, "running"), "running");
        assert_eq!(paint(true, Style::Green, "running"), "\x1b[32mrunning\x1b[0m");
        assert_eq!(paint(true, Style::BoldRed, "error"), "\x1b[1;31merror\x1b[0m");
        assert_eq!(paint(true, Style::Bold, ""), "");
    }

    #[test]
    fn test_color_mode() {
        assert_eq!(color_mode(), ColorMode::Auto);
        set_color_mode(ColorMode::Never);
        assert_eq!(color_mode(), ColorMode::Never);
        set_color_mode(ColorMode::Always);
        assert_eq!(color_mode(), ColorMode::Always);
        set_color_mode(ColorMode::Auto);
    }
}
