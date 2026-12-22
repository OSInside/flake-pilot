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
//! Listing of the container images of the podman engine
//!
//! The images are the ones of the podman setup the caller works
//! with, the system wide setup for root and the rootless setup of
//! any other user. Besides what podman knows about an image the
//! listing provides the flake applications registered with it
//!
use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ubyte::ByteUnit;

use flakes::config::read_storage_conf;
use flakes::podman as engine;

use crate::app;
use crate::cli::ListFormat;
use crate::{defaults, output};
use flakes::report::report;

// PodmanImage is an image as podman reports it through
// podman images --format json. Only the fields of interest
// are read
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PodmanImage {
    id: String,
    /// The names of the image, e.g docker.io/library/foo:latest.
    /// An image without a name is not provided with names
    #[serde(default)]
    names: Option<Vec<String>>,
    /// Creation time as seconds since the epoch
    #[serde(default)]
    created: Option<i64>,
    /// Size of the image in bytes
    #[serde(default)]
    size: Option<u64>,
    /// The image is stored in an additional read-only image store
    #[serde(default)]
    read_only: bool,
}

// ImageInfo represents one container image as it is
// presented by the images command
#[derive(Debug, Serialize, PartialEq)]
pub struct ImageInfo {
    /// Name of the image. An image with more than one name is
    /// provided once per name, an image without a name as None
    pub name: Option<String>,
    /// Image ID as podman reports it
    pub id: String,
    /// Creation time as seconds since the epoch
    pub created: Option<i64>,
    /// Size of the image in bytes
    pub size: Option<u64>,
    /// The image is stored in an additional read-only image
    /// store, e.g the add-on store of the system wide setup,
    /// rather than in the graphroot
    pub read_only: bool,
    /// The flake applications registered with the image as their
    /// container, base container or layer
    pub flakes: Vec<String>,
}

pub fn images(usermode: bool, format: ListFormat) -> bool {
    /*!
    Print the container images of the podman setup of the caller
    in the requested output format
    !*/
    let podman_images = match read_podman_images(usermode) {
        Ok(podman_images) => podman_images,
        Err(error) => {
            report(
                "Reading failed",
                &format!(
                    "Reading the container images of the {} failed: {error}",
                    engine::storage_description(usermode)
                )
            );
            return false
        }
    };
    let images = image_list(podman_images, &image_flakes(usermode));
    match format {
        ListFormat::Table => show_as_table(&images, usermode),
        ListFormat::Tree => show_as_tree(&images, usermode),
        ListFormat::Json => output::print_json(&images),
        ListFormat::Csv => show_as_csv(&images),
    }
    true
}

fn read_podman_images(usermode: bool) -> Result<Vec<PodmanImage>, String> {
    /*!
    Ask podman for the images of the given setup

    The graphroot of a setup is created by podman on first use,
    e.g when the first image is pulled. Until then the storage
    holds no images and podman fails on the missing directory.
    Such a storage is reported as an empty one
    !*/
    if ! graphroot_exists(usermode) {
        debug!("podman graphroot does not exist, no images present");
        return Ok(Vec::new())
    }
    let mut call = engine::setup_podman_call(usermode);
    call.arg("images").arg("--format").arg("json");
    debug!("{:?} {:?}", call.get_program(), call.get_args());
    let output = call.output().map_err(|error| error.to_string())?;
    if ! output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(
            stderr.lines().map(str::trim).rfind(|line| ! line.is_empty())
                .map(|line| line.trim_start_matches("Error: ").to_string())
                .unwrap_or_else(|| format!("podman failed with {}", output.status))
        )
    }
    parse_podman_images(&String::from_utf8_lossy(&output.stdout))
}

fn graphroot_exists(usermode: bool) -> bool {
    /*!
    Check if the graphroot of the given setup exists. A storage
    conf which cannot be read or does not set a graphroot is left
    to podman to deal with
    !*/
    match read_storage_conf(usermode) {
        Ok(storage) => match storage.get("graphroot") {
            Some(graphroot) if ! graphroot.is_empty() => {
                Path::new(graphroot).exists()
            },
            _ => true
        },
        Err(_) => true
    }
}

fn parse_podman_images(json: &str) -> Result<Vec<PodmanImage>, String> {
    /*!
    Read the output of podman images --format json. podman
    reports no images as an empty output or as null
    !*/
    if json.trim().is_empty() {
        return Ok(Vec::new())
    }
    serde_json::from_str::<Option<Vec<PodmanImage>>>(json)
        .map(Option::unwrap_or_default)
        .map_err(|error| format!("Invalid podman output: {error}"))
}

fn image_flakes(usermode: bool) -> HashMap<String, Vec<String>> {
    /*!
    Provide the flake applications registered with an image by
    the ID of the image

    A registration references an image by the name it was
    registered with, which can be a short name. The names are
    resolved to the image IDs by podman. A name podman does not
    resolve references an image which is not present and is
    left out
    !*/
    let mut resolved: HashMap<String, Option<String>> = HashMap::new();
    let mut image_flakes: HashMap<String, Vec<String>> = HashMap::new();
    for app_name in app::app_names(usermode) {
        let container = match app::app_details(&app_name, usermode) {
            Ok(app_conf) => app_conf.container,
            Err(error) => {
                debug!("Ignoring flake {app_name}: {error}");
                continue
            }
        };
        let Some(container) = container else { continue };
        let references = container.base_container.into_iter()
            .chain(container.layers.unwrap_or_default())
            .chain(Some(container.name));
        for reference in references {
            let id = resolved.entry(reference.clone()).or_insert_with(
                || image_id(&reference, usermode)
            );
            if let Some(id) = id {
                let flakes = image_flakes.entry(id.clone()).or_default();
                if ! flakes.contains(&app_name) {
                    flakes.push(app_name.clone());
                }
            }
        }
    }
    image_flakes
}

fn image_id(reference: &str, usermode: bool) -> Option<String> {
    /*!
    Resolve the given image reference to the ID of the image
    !*/
    let mut call = engine::setup_podman_call(usermode);
    call.arg("image").arg("inspect").arg("--format").arg("{{.Id}}")
        .arg(reference);
    debug!("{:?} {:?}", call.get_program(), call.get_args());
    match call.output() {
        Ok(output) if output.status.success() => {
            let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
            (! id.is_empty()).then_some(id)
        },
        _ => None
    }
}

fn image_list(
    podman_images: Vec<PodmanImage>,
    image_flakes: &HashMap<String, Vec<String>>
) -> Vec<ImageInfo> {
    /*!
    Combine the images podman reports with the flakes registered
    with them. An image is provided once per name, sorted by name,
    the images without a name last
    !*/
    let mut images: Vec<ImageInfo> = Vec::new();
    for image in podman_images {
        let mut flakes = image_flakes.get(&image.id)
            .cloned().unwrap_or_default();
        flakes.sort();
        let names: Vec<Option<String>> = match image.names {
            Some(names) if ! names.is_empty() => {
                names.into_iter().map(Some).collect()
            },
            _ => vec![None]
        };
        for name in names {
            images.push(ImageInfo {
                name,
                id: image.id.clone(),
                created: image.created,
                size: image.size,
                read_only: image.read_only,
                flakes: flakes.clone(),
            });
        }
    }
    images.sort_by(|a, b| match (&a.name, &b.name) {
        (Some(a), Some(b)) => a.cmp(b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.id.cmp(&b.id),
    });
    images
}

fn headline(usermode: bool) {
    /*!
    Print the headline of the human readable formats
    !*/
    println!(
        "Container images in the {}", engine::storage_description(usermode)
    );
    println!();
}

fn show_as_table(images: &[ImageInfo], usermode: bool) {
    /*!
    Print images as human readable table with a headline
    !*/
    headline(usermode);
    if images.is_empty() {
        println!("No image(s) found");
        return;
    }
    let rows: Vec<Vec<String>> = images.iter().map(|image| vec![
        output::column_value(image.name.as_ref()),
        short_id(&image.id),
        output::column_value(image.created.map(format_time).as_ref()),
        output::column_value(image.size.map(human_size).as_ref()),
        store(image).to_string(),
        flake_list(image, defaults::FLAKE_LIST_NO_VALUE),
    ]).collect();
    output::print_table(&defaults::FLAKE_IMAGES_COLUMNS, &rows);
}

fn show_as_tree(images: &[ImageInfo], usermode: bool) {
    /*!
    Print images as human readable trees with a headline, one
    tree per image name
    !*/
    headline(usermode);
    if images.is_empty() {
        println!("No image(s) found");
        return;
    }
    output::print_tree(&image_trees(images));
}

fn image_trees(images: &[ImageInfo]) -> Vec<output::TreeNode> {
    /*!
    Tree representation of the given images. The node is the name
    of the image, below it are the details of the image as the
    table format shows them. Values which are not set are left out
    !*/
    images.iter().map(|image| output::TreeNode::with_children(
        &output::paint(
            output::Style::Bold,
            image.name.as_deref().unwrap_or(defaults::FLAKE_LIST_NO_VALUE)
        ),
        output::fields(&[
            ("id", Some(short_id(&image.id))),
            ("created", image.created.map(format_time)),
            ("size", image.size.map(human_size)),
            ("store", Some(store(image).to_string())),
            ("flakes", Some(flake_list(image, "")).filter(|f| ! f.is_empty())),
        ])
    )).collect()
}

fn show_as_csv(images: &[ImageInfo]) {
    /*!
    Print images as comma separated values, machine readable.
    Values which are not set are printed as empty fields
    !*/
    let rows: Vec<Vec<String>> = images.iter().map(|image| vec![
        image.name.as_deref().unwrap_or_default().to_string(),
        image.id.to_string(),
        image.created.map(|created| created.to_string()).unwrap_or_default(),
        image.size.map(|size| size.to_string()).unwrap_or_default(),
        store(image).to_string(),
        flake_list(image, ""),
    ]).collect();
    output::print_csv(&rows);
}

fn store(image: &ImageInfo) -> &'static str {
    /*!
    Name of the kind of store the image is in
    !*/
    if image.read_only {
        defaults::FLAKE_IMAGE_STORE_READ_ONLY
    } else {
        defaults::FLAKE_IMAGE_STORE_LOCAL
    }
}

fn flake_list(image: &ImageInfo, no_value: &str) -> String {
    /*!
    Representation of the flakes registered with an image
    !*/
    if image.flakes.is_empty() {
        no_value.to_string()
    } else {
        image.flakes.join(" ")
    }
}

fn short_id(id: &str) -> String {
    /*!
    Like podman does, the image ID is shown abbreviated
    !*/
    id.chars().take(defaults::FLAKE_SHOW_ID_LEN).collect()
}

fn human_size(size: u64) -> String {
    /*!
    Size in a unit that suits it
    !*/
    ByteUnit::from(size).to_string()
}

fn format_time(timestamp: i64) -> String {
    /*!
    Render seconds since the epoch as UTC date and time in the
    format YYYY-MM-DD HH:MM

    The calendar date is computed from the number of days since
    the epoch in the proleptic Gregorian calendar
    !*/
    let days = timestamp.div_euclid(86400);
    let seconds = timestamp.rem_euclid(86400);
    // shift the epoch to 0000-03-01, the start of a 400 year era
    // with the leap day at the end of the year
    let shifted = days + 719468;
    let era = shifted.div_euclid(146097);
    let day_of_era = shifted.rem_euclid(146097);
    let year_of_era = (
        day_of_era - day_of_era / 1460 + day_of_era / 36524
        - day_of_era / 146096
    ) / 365;
    let day_of_year = day_of_era
        - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        seconds / 3600, seconds % 3600 / 60
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        format_time, image_list, image_trees, parse_podman_images,
        short_id, ImageInfo
    };
    use crate::output::TreeNode;

    // shortened output of podman images --format json
    const PODMAN_IMAGES: &str = r#"[
      {
        "Id": "3f57d9401f8d42f986df300f0c69192fc41da28ccc8d797829467780db3dd741",
        "ParentId": "",
        "RepoTags": ["docker.io/library/alpine:latest"],
        "Size": 8076800,
        "Containers": 0,
        "ReadOnly": false,
        "Names": [
          "docker.io/library/alpine:latest", "localhost/alpine:3"
        ],
        "Created": 1700000000,
        "CreatedAt": "2023-11-14T22:13:20Z"
      },
      {
        "Id": "aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44",
        "Size": 1024,
        "ReadOnly": true,
        "Names": ["registry.opensuse.org/base:latest"],
        "Created": 951782400
      },
      {
        "Id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "Size": 2048,
        "ReadOnly": false,
        "Names": null,
        "Created": 0
      }
    ]"#;

    #[test]
    fn test_parse_podman_images() {
        let images = parse_podman_images(PODMAN_IMAGES).unwrap();
        assert_eq!(3, images.len());
        assert_eq!(Some(8076800), images[0].size);
        assert!(images[1].read_only);
        assert!(images[2].names.is_none());
        // podman reports no images as empty output or as null
        assert!(parse_podman_images("").unwrap().is_empty());
        assert!(parse_podman_images("null").unwrap().is_empty());
        assert!(parse_podman_images("[]").unwrap().is_empty());
        assert!(parse_podman_images("no json").is_err());
    }

    #[test]
    fn test_image_list() {
        let image_flakes = HashMap::from([(
            "3f57d9401f8d42f986df300f0c69192fc41da28ccc8d797829467780db3dd741"
                .to_string(),
            vec!["zsh".to_string(), "bash".to_string()]
        )]);
        let images = image_list(
            parse_podman_images(PODMAN_IMAGES).unwrap(), &image_flakes
        );
        // one entry per name, sorted by name, images without a name last
        let names: Vec<Option<&str>> = images.iter()
            .map(|image| image.name.as_deref()).collect();
        assert_eq!(
            vec![
                Some("docker.io/library/alpine:latest"),
                Some("localhost/alpine:3"),
                Some("registry.opensuse.org/base:latest"),
                None
            ],
            names
        );
        // the flakes of an image are provided with each of its names
        assert_eq!(vec!["bash", "zsh"], images[0].flakes);
        assert_eq!(vec!["bash", "zsh"], images[1].flakes);
        assert!(images[2].flakes.is_empty());
        assert!(images[2].read_only);
    }

    #[test]
    fn test_image_trees() {
        let image = ImageInfo {
            name: None,
            id: "0123456789abcdef".to_string(),
            created: None,
            size: None,
            read_only: false,
            flakes: Vec::new(),
        };
        // values which are not set are left out
        assert_eq!(
            vec![TreeNode::with_children("-", vec![
                TreeNode::new("id:    0123456789ab"),
                TreeNode::new("store: local"),
            ])],
            image_trees(&[image])
        );
    }

    #[test]
    fn test_short_id() {
        assert_eq!("0123456789ab", short_id("0123456789abcdef"));
        assert_eq!("0123", short_id("0123"));
    }

    #[test]
    fn test_format_time() {
        assert_eq!("1970-01-01 00:00", format_time(0));
        assert_eq!("2023-11-14 22:13", format_time(1700000000));
        // leap day
        assert_eq!("2000-02-29 00:00", format_time(951782400));
        assert_eq!("1969-12-31 23:59", format_time(-60));
    }
}
