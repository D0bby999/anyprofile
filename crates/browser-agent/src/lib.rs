// SPDX-License-Identifier: AGPL-3.0-or-later

//! CDP automation hub, accessibility snapshots, human-like input, image annotation, recipes, and AI helpers.

pub mod ai;
pub mod automation;
pub mod hub;
pub mod imgmark;
pub mod recipe;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::Cursor;

    use image::codecs::jpeg::JpegEncoder;
    use image::{Rgb, RgbImage};
    use serde_json::json;
    use tempfile::tempdir;

    use crate::{automation, hub, imgmark, recipe};

    #[test]
    fn imgmark_diff_and_annotate() {
        let (d, is_diff) = imgmark::snapshot_diff("a\nb\nc\nd\n", "a\nb\nX\nd\n");
        assert!(is_diff);
        assert!(d.contains("- c") && d.contains("+ X"));

        let mut img = RgbImage::new(100, 100);
        for p in img.pixels_mut() {
            *p = Rgb([20, 20, 20]);
        }
        let mut raw = Cursor::new(Vec::new());
        JpegEncoder::new_with_quality(&mut raw, 80)
            .encode_image(&img)
            .unwrap();
        let out = imgmark::annotate_jpeg(
            raw.get_ref(),
            &[imgmark::MarkBox {
                label: "E12".into(),
                x1: 10,
                y1: 20,
                x2: 60,
                y2: 70,
            }],
            80,
        )
        .unwrap();
        assert!(out.starts_with(&[0xff, 0xd8]));
    }

    #[test]
    fn recipe_parse_and_render() {
        let md = b"---\nname: login-flow\ndescription: Sign in to site\narguments:\n  - name: email\n    description: Account email\n    required: true\n---\nOpen page and enter {{email}}.\n";
        let r = recipe::parse("login.md", md).unwrap();
        assert_eq!(r.name, "login-flow");
        assert_eq!(r.args.len(), 1);
        let mut args = HashMap::new();
        args.insert("email".into(), "a@b.com".into());
        assert_eq!(r.render(&args).unwrap(), "Open page and enter a@b.com.");
    }

    #[test]
    fn flow_store_crud() {
        let dir = tempdir().unwrap();
        let fs = automation::FlowStore::new(dir.path());
        let saved = fs
            .save(automation::SavedFlow {
                name: "checkout".into(),
                surface: "browser".into(),
                steps: vec![json!({"op": "click", "ref": "e1"})],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.name, "checkout");
        assert_eq!(fs.list().unwrap().len(), 1);
        fs.delete("checkout").unwrap();
        assert!(fs.list().unwrap().is_empty());
    }

    #[test]
    fn format_ax_tree_interactive() {
        let ax = json!({
            "nodes": [
                {"ignored": false, "role": {"value": "heading"}, "name": {"value": "Welcome"}, "backendDOMNodeId": 1},
                {"ignored": false, "role": {"value": "button"}, "name": {"value": "Sign In"}, "backendDOMNodeId": 42}
            ]
        });
        let inter = hub::format_ax_tree(&ax, true, 4000);
        assert!(!inter.contains("Welcome"));
        assert!(inter.contains("[e42] button \"Sign In\""));
    }
}
