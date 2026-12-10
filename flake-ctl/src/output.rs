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
use serde::Serialize;
use std::env;
use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};
use crate::cli::ColorMode;
use crate::defaults;

// Whether the output to stdout is colored, see init_color()
static COLOR: AtomicBool = AtomicBool::new(false);

// Style is the way a part of the human readable output is
// highlighted if the output is colored
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Bold,
    Dim,
    Red,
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
            Style::Green => "32",
            Style::Yellow => "33",
            Style::Cyan => "36",
        }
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
                && env::var("TERM").map_or(true, |term| term != "dumb")
        }
    }
}

pub fn init_color(mode: ColorMode) {
    /*!
    Set up the coloring of the human readable output to stdout,
    see use_color()
    !*/
    COLOR.store(
        use_color(mode, std::io::stdout().is_terminal()), Ordering::Relaxed
    );
}

pub fn paint(style: Style, text: &str) -> String {
    /*!
    Highlight the given text in the given style if the output is
    colored, otherwise the text is provided unchanged
    !*/
    paint_with(COLOR.load(Ordering::Relaxed), style, text)
}

fn paint_with(color: bool, style: Style, text: &str) -> String {
    /*!
    Highlight the given text in the given style if color is set
    !*/
    if text.is_empty() || ! color {
        return text.to_string()
    }
    format!("\x1b[{}m{text}\x1b[0m", style.code())
}

pub fn status_style(status: &str) -> Style {
    /*!
    Style of an instance status: a running instance is shown in
    green, a stopped one in yellow and one whose status cannot be
    read in red
    !*/
    match status {
        defaults::INSTANCE_RUNNING => Style::Green,
        defaults::INSTANCE_STOPPED => Style::Yellow,
        _ => Style::Red
    }
}

// TreeNode is one entry of the tree format, a line of text and
// the entries below it
#[derive(Debug, Default, PartialEq)]
pub struct TreeNode {
    pub label: String,
    pub children: Vec<TreeNode>,
}

impl TreeNode {
    pub fn new(label: &str) -> Self {
        TreeNode { label: label.to_string(), children: Vec::new() }
    }

    pub fn with_children(label: &str, children: Vec<TreeNode>) -> Self {
        TreeNode { label: label.to_string(), children }
    }
}

// TreeBranches are the characters the branches of a tree
// are drawn with
struct TreeBranches {
    item: &'static str,
    last: &'static str,
    pipe: &'static str,
    space: &'static str,
}

const TREE_BRANCHES_UNICODE: TreeBranches = TreeBranches {
    item: "├── ", last: "└── ", pipe: "│   ", space: "    "
};

const TREE_BRANCHES_ASCII: TreeBranches = TreeBranches {
    item: "|-- ", last: "`-- ", pipe: "|   ", space: "    "
};

pub fn fields(fields: &[(&str, Option<String>)]) -> Vec<TreeNode> {
    /*!
    Provide the given name and value pairs as tree entries, the
    values aligned below each other. A pair without a value is
    left out
    !*/
    let width = fields.iter()
        .filter(|(_, value)| value.is_some())
        .map(|(name, _)| name.chars().count())
        .max().unwrap_or_default();
    fields.iter()
        .filter_map(|(name, value)| value.as_ref().map(
            |value| TreeNode::new(&format!(
                "{}{} {value}",
                paint(Style::Cyan, &format!("{name}:")),
                " ".repeat(width - name.chars().count())
            ))
        ))
        .collect()
}

pub fn print_tree(trees: &[TreeNode]) {
    /*!
    Print trees human readable, separated by an empty line

    The branches are drawn with line drawing characters if the
    output is a terminal, and with ASCII characters otherwise,
    e.g if the output is written to a log file
    !*/
    let branches = if std::io::stdout().is_terminal() {
        &TREE_BRANCHES_UNICODE
    } else {
        &TREE_BRANCHES_ASCII
    };
    let trees: Vec<String> = trees.iter()
        .map(|tree| tree_lines(tree, branches).join("\n")).collect();
    if ! trees.is_empty() {
        println!("{}", trees.join("\n\n"));
    }
}

fn tree_lines(tree: &TreeNode, branches: &TreeBranches) -> Vec<String> {
    /*!
    Provide the lines of the given tree, its root at the top
    !*/
    let mut lines = vec![tree.label.to_string()];
    add_tree_lines(&mut lines, &tree.children, "", branches);
    lines
}

fn add_tree_lines(
    lines: &mut Vec<String>, nodes: &[TreeNode], indent: &str,
    branches: &TreeBranches
) {
    /*!
    Add the lines of the given nodes, which are the children of
    a node indented by indent
    !*/
    for (index, node) in nodes.iter().enumerate() {
        let last = index + 1 == nodes.len();
        let branch = if last { branches.last } else { branches.item };
        lines.push(format!(
            "{}{}", paint(Style::Dim, &format!("{indent}{branch}")), node.label
        ));
        let child_indent = format!(
            "{indent}{}", if last { branches.space } else { branches.pipe }
        );
        add_tree_lines(lines, &node.children, &child_indent, branches);
    }
}

pub fn print_table(headline: &[&str], rows: &[Vec<String>]) {
    /*!
    Print rows as human readable table below the given headline
    !*/
    let headline: Vec<String> = headline
        .iter().map(|column| column.to_string()).collect();
    let mut widths: Vec<usize> = headline
        .iter().map(|column| column.chars().count()).collect();
    for row in rows {
        for (column, value) in row.iter().enumerate() {
            widths[column] = widths[column].max(value.chars().count());
        }
    }
    let ruler: Vec<String> = widths
        .iter().map(|width| "-".repeat(*width)).collect();
    let color = COLOR.load(Ordering::Relaxed);
    println!("{}", table_row(&headline, &widths, color, |_, _| Some(Style::Bold)));
    println!("{}", table_row(&ruler, &widths, color, |_, _| Some(Style::Dim)));
    for row in rows {
        println!("{}", table_row(
            row, &widths, color,
            |column, value| cell_style(&headline[column], value)
        ));
    }
}

fn cell_style(column: &str, value: &str) -> Option<Style> {
    /*!
    Style of a table cell in the given column: a value which is
    not set is dimmed, the name of the flake or instance in the
    first column is bold and the status is colored, see
    status_style()
    !*/
    if value == defaults::FLAKE_LIST_NO_VALUE {
        Some(Style::Dim)
    } else if column == "NAME" {
        Some(Style::Bold)
    } else if column == "STATUS" {
        Some(status_style(value))
    } else {
        None
    }
}

fn table_row(
    row: &[String], widths: &[usize], color: bool,
    style: impl Fn(usize, &str) -> Option<Style>
) -> String {
    /*!
    Provide one table row, columns padded to the given widths.
    The last column is not padded to avoid trailing blanks. With
    color each value is highlighted in the style the given
    function provides for its column, the padding is computed
    from the plain value
    !*/
    let mut line = String::new();
    for (column, value) in row.iter().enumerate() {
        match style(column, value) {
            Some(style) => line.push_str(&paint_with(color, style, value)),
            None => line.push_str(value)
        }
        if column + 1 < row.len() {
            let padding = widths[column] - value.chars().count();
            line.push_str(&" ".repeat(padding));
            line.push_str(defaults::FLAKE_LIST_COLUMN_SPACING);
        }
    }
    line
}

pub fn print_json<T: Serialize>(records: &T) {
    /*!
    Print records as JSON, machine readable. Values which
    could not be read are set to null
    !*/
    match serde_json::to_string_pretty(records) {
        Ok(json) => println!("{json}"),
        Err(error) => panic!("Failed to serialize records: {:?}", error)
    }
}

pub fn print_csv(rows: &[Vec<String>]) {
    /*!
    Print rows as comma separated values, machine readable.
    Values which could not be read are printed as empty fields
    !*/
    for row in rows {
        let fields: Vec<String> = row
            .iter().map(|field| csv_field(field)).collect();
        println!("{}", fields.join(","));
    }
}

fn csv_field(value: &str) -> String {
    /*!
    Quote a CSV field if it contains characters with a
    special meaning in CSV data
    !*/
    if value.chars().any(|char| matches!(char, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

pub fn column_value(value: Option<&String>) -> String {
    /*!
    Table representation of an optional value
    !*/
    match value {
        Some(value) => value.to_string(),
        None => defaults::FLAKE_LIST_NO_VALUE.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        cell_style, fields, paint_with, status_style, table_row, tree_lines,
        use_color, Style, TreeNode, TREE_BRANCHES_ASCII, TREE_BRANCHES_UNICODE
    };
    use crate::cli::ColorMode;

    #[test]
    fn test_use_color() {
        // only this test touches these variables
        std::env::remove_var("NO_COLOR");
        std::env::set_var("TERM", "xterm");
        assert!(use_color(ColorMode::Auto, true));
        assert!(! use_color(ColorMode::Auto, false));
        assert!(use_color(ColorMode::Always, false));
        assert!(! use_color(ColorMode::Never, true));
        // the terminal cannot show colors
        std::env::set_var("TERM", "dumb");
        assert!(! use_color(ColorMode::Auto, true));
        assert!(use_color(ColorMode::Always, true));
        std::env::set_var("TERM", "xterm");
        // the user does not want colors, an empty value is unset
        std::env::set_var("NO_COLOR", "1");
        assert!(! use_color(ColorMode::Auto, true));
        assert!(use_color(ColorMode::Always, true));
        std::env::set_var("NO_COLOR", "");
        assert!(use_color(ColorMode::Auto, true));
        std::env::remove_var("NO_COLOR");
    }

    #[test]
    fn test_paint_with() {
        assert_eq!(paint_with(false, Style::Green, "running"), "running");
        assert_eq!(
            paint_with(true, Style::Green, "running"),
            "\x1b[32mrunning\x1b[0m"
        );
        assert_eq!(paint_with(true, Style::Bold, ""), "");
    }

    #[test]
    fn test_status_style() {
        assert_eq!(status_style("running"), Style::Green);
        assert_eq!(status_style("stopped"), Style::Yellow);
        assert_eq!(status_style("unknown"), Style::Red);
    }

    #[test]
    fn test_table_row() {
        let row = vec!["myapp".to_string(), "running".to_string(), "-".to_string()];
        let widths = [7, 9, 1];
        let style = |column: usize, value: &str| cell_style(
            ["NAME", "STATUS", "IMAGE"][column], value
        );
        assert_eq!(
            table_row(&row, &widths, false, style), "myapp    running    -"
        );
        // the padding is computed from the plain values
        assert_eq!(
            table_row(&row, &widths, true, style),
            "\x1b[1mmyapp\x1b[0m    \x1b[32mrunning\x1b[0m    \x1b[2m-\x1b[0m"
        );
    }

    fn tree() -> TreeNode {
        TreeNode::with_children("root", vec![
            TreeNode::with_children("one", vec![
                TreeNode::new("one.a"), TreeNode::new("one.b")
            ]),
            TreeNode::with_children("two", vec![TreeNode::new("two.a")]),
        ])
    }

    #[test]
    fn test_tree_lines() {
        assert_eq!(
            tree_lines(&tree(), &TREE_BRANCHES_UNICODE),
            vec![
                "root",
                "├── one",
                "│   ├── one.a",
                "│   └── one.b",
                "└── two",
                "    └── two.a",
            ]
        );
        assert_eq!(
            tree_lines(&tree(), &TREE_BRANCHES_ASCII),
            vec![
                "root",
                "|-- one",
                "|   |-- one.a",
                "|   `-- one.b",
                "`-- two",
                "    `-- two.a",
            ]
        );
        assert_eq!(tree_lines(&TreeNode::new("leaf"), &TREE_BRANCHES_ASCII), vec!["leaf"]);
    }

    #[test]
    fn test_fields() {
        assert_eq!(
            fields(&[
                ("app", Some("/usr/bin/myapp".to_string())),
                ("unknown_value", None),
                ("config", Some("myapp.yaml".to_string())),
            ]),
            vec![
                TreeNode::new("app:    /usr/bin/myapp"),
                TreeNode::new("config: myapp.yaml"),
            ]
        );
        assert!(fields(&[("app", None)]).is_empty());
    }
}
