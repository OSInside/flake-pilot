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
//! Report errors to the user of flake-ctl, a pilot or the helper
//!
//! If stderr is a terminal the error is drawn as a box with the
//! kind of the error as its title and the message wrapped to the
//! width of the terminal. Otherwise, e.g. if stderr is redirected
//! to a file or the journal, the error is logged as one record
//! through the logger of the program
use std::env;
use std::io::Write;
use crate::error::FlakeError;
use crate::terminal::{self, Stream, Style};

// Width limits of the error box, including its border
const MIN_WIDTH: usize = 40;
const MAX_WIDTH: usize = 80;

// Characters the box is drawn with
struct Border {
    top_left: &'static str,
    top_right: &'static str,
    bottom_left: &'static str,
    bottom_right: &'static str,
    horizontal: &'static str,
    vertical: &'static str,
}

const UNICODE_BORDER: Border = Border {
    top_left: "╭", top_right: "╮",
    bottom_left: "╰", bottom_right: "╯",
    horizontal: "─", vertical: "│",
};

// Rounded corners in ASCII, for a terminal without UTF-8
const ASCII_BORDER: Border = Border {
    top_left: ".", top_right: ".",
    bottom_left: "'", bottom_right: "'",
    horizontal: "-", vertical: "|",
};

// How the box is drawn, see BoxStyle::detect()
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxStyle {
    pub width: usize,
    pub unicode: bool,
    pub color: bool,
}

impl BoxStyle {
    pub fn detect() -> Option<BoxStyle> {
        /*!
        Style of the error box for stderr, None if stderr is not
        a terminal which can show it

        The width follows the terminal, limited to MAX_WIDTH. The
        box is drawn with unicode characters in a UTF-8 locale and
        in red if stderr is colored, see the terminal module
        !*/
        if ! terminal::can_draw(Stream::Stderr) {
            return None
        }
        Some(BoxStyle {
            width: terminal::width(Stream::Stderr)
                .unwrap_or(MAX_WIDTH).clamp(MIN_WIDTH, MAX_WIDTH),
            unicode: terminal::is_utf8_locale(),
            color: terminal::is_colored(Stream::Stderr),
        })
    }
}

pub fn report_error(error: &FlakeError) {
    /*!
    Report the given error, its kind is the title of the report
    !*/
    report(&error.title(), &error.message())
}

pub fn report(title: &str, message: &str) {
    /*!
    Report an error with the given title and message, as a box on
    a terminal and as a log record otherwise
    !*/
    match BoxStyle::detect() {
        Some(style) => {
            // A carriage return per line keeps the box intact if the
            // terminal is in raw mode, e.g while a VM is attached
            let text = render_box(&pilot_name(), title, message, style)
                .replace('\n', "\r\n");
            // Nothing left to tell if stderr fails
            let _ = std::io::stderr().write_all(text.as_bytes());
        },
        None if log::max_level() == log::LevelFilter::Off => {
            // No logger set up yet
            eprintln!("{}: {title}: {}", pilot_name(), one_line(message))
        },
        None => {
            // Log in the name of the program, e.g firecracker_pilot
            let target = pilot_name().replace('-', "_");
            error!(
                target: &target,
                "{title}: {}", one_line(message)
            )
        },
    }
}

pub fn one_line(message: &str) -> String {
    /*!
    Join the lines of the message into one, a line which is not
    the end of a sentence is ended with a full stop
    !*/
    let mut text = String::new();
    for line in message.trim().lines().map(str::trim) {
        if line.is_empty() {
            continue
        }
        if ! text.is_empty() {
            if ! text.ends_with(['.', '!', '?', ':']) {
                text.push('.');
            }
            text.push(' ');
        }
        text.push_str(line);
    }
    text
}

pub fn render_box(
    pilot: &str, title: &str, message: &str, style: BoxStyle
) -> String {
    /*!
    Draw the message wrapped into a box of the given style with
    the pilot and the title in its top border
    !*/
    let border = if style.unicode { &UNICODE_BORDER } else { &ASCII_BORDER };
    let red = |text: &str| terminal::paint(style.color, Style::Red, text);
    // Space for text between "│ " and " │"
    let inner = style.width - 4;
    let mut heading = format!("{pilot}: {title}");
    if heading.chars().count() > inner - 2 {
        heading = truncate(&heading, inner - 2);
    }
    let rule = |count: usize| border.horizontal.repeat(count);

    let mut text = String::new();
    // ╭─ pilot: title ───────╮
    text.push_str(&format!(
        "{} {} {}\n",
        red(&format!("{}{}", border.top_left, rule(1))),
        terminal::paint(style.color, Style::BoldRed, &heading),
        red(&format!(
            "{}{}",
            rule(style.width - 5 - heading.chars().count()), border.top_right
        ))
    ));
    for line in wrap(message, inner) {
        let fill = " ".repeat(inner - line.chars().count());
        text.push_str(&format!(
            "{} {line}{fill} {}\n", red(border.vertical), red(border.vertical)
        ));
    }
    // ╰──────────────────────╯
    text.push_str(&format!(
        "{}\n",
        red(&format!(
            "{}{}{}",
            border.bottom_left, rule(style.width - 2), border.bottom_right
        ))
    ));
    text
}

pub fn wrap(message: &str, width: usize) -> Vec<String> {
    /*!
    Wrap the message into lines of at most width characters

    Lines of the message are kept, words are not broken unless
    they are longer than a line. A command quoted in single quotes
    is kept on one line if it fits on one. A line indented in the
    message, e.g an entry of a list, is wrapped at its indentation
    !*/
    let mut lines = Vec::new();
    for paragraph in message.trim_end().lines().skip_while(
        |paragraph| paragraph.trim().is_empty()
    ) {
        let content = paragraph.trim_start();
        let indent_width = (paragraph.len() - content.len()).min(width / 2);
        let indent = " ".repeat(indent_width);
        let width = width - indent_width;
        let mut line = String::new();
        for word in tokens(content) {
            for part in split_long(&word, width) {
                let line_length = line.chars().count();
                if line_length == 0 {
                    line = part;
                } else if line_length + 1 + part.chars().count() <= width {
                    line.push(' ');
                    line.push_str(&part);
                } else {
                    lines.push(format!("{indent}{}", std::mem::take(&mut line)));
                    line = part;
                }
            }
        }
        lines.push(format!("{indent}{line}"));
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn tokens(paragraph: &str) -> Vec<String> {
    /*!
    Split the paragraph into words, a text in single quotes is
    one word, e.g 'flake-ctl firecracker network add'
    !*/
    let mut tokens: Vec<String> = Vec::new();
    let mut quoted: Option<String> = None;
    for word in paragraph.split_whitespace() {
        match quoted.as_mut() {
            Some(text) => {
                text.push(' ');
                text.push_str(word);
                if word.contains('\'') {
                    tokens.push(quoted.take().unwrap());
                }
            },
            None => {
                if word.starts_with('\'') && word[1..].find('\'').is_none() {
                    quoted = Some(word.to_string());
                } else {
                    tokens.push(word.to_string());
                }
            }
        }
    }
    // An unterminated quote is a sequence of normal words
    if let Some(text) = quoted {
        tokens.extend(text.split(' ').map(str::to_string));
    }
    tokens
}

fn split_long(word: &str, width: usize) -> Vec<String> {
    /*!
    Split a word which does not fit on a line, a quoted text at
    its spaces first
    !*/
    if word.chars().count() <= width {
        return vec![word.to_string()]
    }
    if word.contains(' ') {
        return word.split(' ')
            .flat_map(|part| split_long(part, width))
            .collect()
    }
    let chars: Vec<char> = word.chars().collect();
    chars.chunks(width).map(|chunk| chunk.iter().collect()).collect()
}

fn truncate(text: &str, width: usize) -> String {
    let mut short: String = text.chars().take(width - 1).collect();
    short.push('…');
    short
}

fn pilot_name() -> String {
    /*!
    Name of the running program. A flake calls its pilot through
    a symbolic link named after the application, the binary it
    resolves to is the pilot
    !*/
    env::current_exe().ok()
        .and_then(|path| {
            path.file_name().map(|name| name.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "flake-pilot".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: BoxStyle = BoxStyle {
        width: 50, unicode: true, color: false
    };

    #[test]
    fn test_render_box() {
        let text = render_box(
            "firecracker-pilot", "File not found",
            "The flake is configured to use a network but its tap \
            device tap-1000_app does not exist. Please call \
            'flake-ctl firecracker network add --app /usr/bin/app' first",
            STYLE
        );
        assert_eq!(text,
            "╭─ firecracker-pilot: File not found ────────────╮\n\
             │ The flake is configured to use a network but   │\n\
             │ its tap device tap-1000_app does not exist.    │\n\
             │ Please call 'flake-ctl firecracker network add │\n\
             │ --app /usr/bin/app' first                      │\n\
             ╰────────────────────────────────────────────────╯\n"
        );
        for line in text.lines() {
            assert_eq!(line.chars().count(), 50);
        }
    }

    #[test]
    fn test_render_box_ascii() {
        let style = BoxStyle { unicode: false, ..STYLE };
        let text = render_box("podman-pilot", "Error", "short", style);
        assert_eq!(text,
            ".- podman-pilot: Error --------------------------.\n\
             | short                                          |\n\
             '------------------------------------------------'\n"
        );
    }

    #[test]
    fn test_render_box_color() {
        let style = BoxStyle { color: true, ..STYLE };
        let text = render_box("podman-pilot", "Error", "short", style);
        assert!(text.starts_with(
            "\x1b[31m╭─\x1b[0m \x1b[1;31mpodman-pilot: Error\x1b[0m \x1b[31m─"
        ));
        assert!(text.contains("\x1b[31m│\x1b[0m short "));
        assert!(text.ends_with("╯\x1b[0m\n"));
    }

    #[test]
    fn test_wrap_keeps_quoted_command() {
        assert_eq!(
            wrap("please call 'flake-ctl init' first", 22),
            vec!["please call", "'flake-ctl init' first"]
        );
    }

    #[test]
    fn test_one_line() {
        assert_eq!(
            one_line(
                "The network setup is not recorded\n\
                Please run 'flake-ctl firecracker network init' first\n"
            ),
            "The network setup is not recorded. Please run \
            'flake-ctl firecracker network init' first"
        );
        assert_eq!(one_line("Failed:\nreason"), "Failed: reason");
    }

    #[test]
    fn test_wrap_keeps_lines() {
        assert_eq!(
            wrap("first line\nsecond line\n", 40),
            vec!["first line", "second line"]
        );
    }

    #[test]
    fn test_wrap_keeps_indentation() {
        assert_eq!(
            wrap("Still running:\n  myapp of user alice\n", 14),
            vec!["Still running:", "  myapp of", "  user alice"]
        );
    }

    #[test]
    fn test_wrap_splits_long_word() {
        assert_eq!(
            wrap("/a/very/long/path/name", 10),
            vec!["/a/very/lo", "ng/path/na", "me"]
        );
    }

    #[test]
    fn test_wrap_unterminated_quote() {
        assert_eq!(
            wrap("it's a test", 40), vec!["it's a test"]
        );
    }
}
