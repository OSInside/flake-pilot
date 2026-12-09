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
use std::io::IsTerminal;
use crate::defaults;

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
                "{name}:{} {value}",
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
        lines.push(format!("{indent}{branch}{}", node.label));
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
    print_table_row(&headline, &widths);
    print_table_row(&ruler, &widths);
    for row in rows {
        print_table_row(row, &widths);
    }
}

fn print_table_row(row: &[String], widths: &[usize]) {
    /*!
    Print one table row, columns padded to the given widths.
    The last column is not padded to avoid trailing blanks
    !*/
    let mut line = String::new();
    for (column, value) in row.iter().enumerate() {
        if column + 1 == row.len() {
            line.push_str(value);
        } else {
            let padding = widths[column] - value.chars().count();
            line.push_str(value);
            line.push_str(&" ".repeat(padding));
            line.push_str(defaults::FLAKE_LIST_COLUMN_SPACING);
        }
    }
    println!("{line}");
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
        fields, tree_lines, TreeNode, TREE_BRANCHES_ASCII,
        TREE_BRANCHES_UNICODE
    };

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
