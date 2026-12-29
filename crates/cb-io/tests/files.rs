use cb_core::kurbo::{Affine, Rect};
use cb_core::*;
use cb_io::*;
use std::path::PathBuf;

/// A file in the temporary folder, removed at the end of the test.
struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("cutbeam-test-{}-{name}", std::process::id())))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn sample() -> Project {
    let mut project = Project::default();
    let mut registry = CommandRegistry::default();
    let image = ImageData::new(3, 2, 5.0, vec![0, 50, 100, 150, 200, 250]).unwrap();
    let mut turned = NewShape::rect(LayerId::Cut(2), 10.0, 10.0, 40.0, 20.0);
    turned.transform = (Affine::rotate(0.3) * Affine::new(turned.transform)).as_coeffs();
    let commands = [
        Command::add(turned),
        Command::add(
            NewShape::new(LayerId::Guide1, ShapeKind::Ellipse { rx: 8.0, ry: 4.0 }).at(90.0, 60.0),
        ),
        Command::add_image(LayerId::Cut(1), image, 150.0, 100.0),
        Command::AddPage {
            name: "verso é".into(),
        },
        Command::add(NewShape::rect(LayerId::Cut(23), 0.1, 0.2, 0.3, 0.4)),
        Command::SelectPage { index: 0 },
        Command::SetProjectInfo {
            name: "boîte".into(),
            notes: "a\nb".into(),
        },
    ];
    for command in commands {
        registry.execute(&mut project, command).unwrap();
    }
    project
}

#[test]
fn project_round_trip_is_exact() {
    let file = TempFile::new("round.cutbeam");
    let project = sample();
    save_project_to_file(&project, &file.0).unwrap();
    let loaded = load_project_from_file(&file.0).unwrap();
    assert_eq!(loaded, project);
    // Saving over an existing file works too.
    save_project_to_file(&loaded, &file.0).unwrap();
    assert_eq!(load_project_from_file(&file.0).unwrap(), project);
}

#[test]
fn unreadable_projects_give_clear_errors() {
    let missing = std::env::temp_dir().join("cutbeam-no-such-file.cutbeam");
    assert!(matches!(
        load_project_from_file(&missing),
        Err(IoError::File { .. })
    ));
    let good = project_file::project_to_json(&sample()).unwrap();
    for bad in ["", "{}", "[1,2]", &good[..good.len() / 2]] {
        assert!(matches!(
            project_file::project_from_json(bad.as_bytes()),
            Err(IoError::NotAProject(_))
        ));
    }
    let newer = good.replace("\"schema_version\": 1", "\"schema_version\": 99");
    assert!(matches!(
        project_file::project_from_json(newer.as_bytes()),
        Err(IoError::NewerVersion { found: 99, .. })
    ));
    let bad_bed = good.replace("\"width_mm\": 300.0", "\"width_mm\": -3.0");
    assert!(matches!(
        project_file::project_from_json(bad_bed.as_bytes()),
        Err(IoError::InvalidProject(_))
    ));
}

fn close(a: Rect, b: Rect) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1]
        .iter()
        .all(|d| d.abs() < 0.01)
}

#[test]
fn svg_keeps_size_place_and_layers() {
    let project = sample();
    let text = svg::export(&project).unwrap();
    let back = svg::import(text.as_bytes()).unwrap();
    assert_eq!(back.shapes.len(), 3);
    assert!(close(back.bounds().unwrap(), project.bounds(&[]).unwrap()));
    assert_eq!(back.shapes[0].layer, LayerId::Cut(2));
    assert!(matches!(back.shapes[2].kind, ShapeKind::Image(_)));
}

#[test]
fn svg_units_and_colours() {
    let text = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 200 100">
        <rect x="0" y="0" width="20" height="20" fill="none" stroke="#ff0000"/>
        <rect x="0" y="80" width="20" height="20" fill="#00ff00"/>
        <image href="C:/Windows/win.ini" width="5" height="5"/></svg>"##;
    let out = svg::import(text.as_bytes()).unwrap();
    assert_eq!(out.shapes.len(), 2);
    // The top of the page has the largest Y.
    assert!(close(
        out.bounds().unwrap(),
        Rect::new(0.0, 0.0, 10.0, 50.0)
    ));
    assert_ne!(out.shapes[0].layer, out.shapes[1].layer);
    assert_eq!(out.filled_layers, [out.shapes[1].layer]);
    for bad in [
        "",
        "<svg",
        "<html/>",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    ] {
        assert!(svg::import(bad.as_bytes()).is_err());
    }
}

#[test]
fn dxf_round_trip_keeps_size() {
    let project = sample();
    let back = dxf::import(dxf::export(&project).as_bytes()).unwrap();
    assert_eq!(back.shapes.len(), 2);
    let ids: Vec<_> = project.shapes()[..2].iter().map(|s| s.id).collect();
    let expected = project.bounds(&ids).unwrap();
    assert!(close(back.bounds().unwrap(), expected));
}

#[test]
fn pictures_load_with_their_size() {
    let mut png = std::io::Cursor::new(Vec::new());
    // One opaque black pixel, one transparent.
    ::image::write_buffer_with_format(
        &mut png,
        &[0, 0, 0, 255, 0, 0, 0, 0],
        2,
        1,
        ::image::ExtendedColorType::Rgba8,
        ::image::ImageFormat::Png,
    )
    .unwrap();
    let file = TempFile::new("photo.png");
    std::fs::write(&file.0, png.into_inner()).unwrap();
    let out = import_file(&file.0, 254.0).unwrap();
    let ShapeKind::Image(image) = &out.shapes[0].kind else {
        panic!()
    };
    assert_eq!(*image.pixels, [0, 255]);
    assert!((image.width_mm - 0.2).abs() < 1e-9);
    assert!(picture::decode(b"not a picture", 254.0).is_err());
    assert!(picture::decode(&[], 0.0).is_err());
    assert!(matches!(
        import_file(&PathBuf::from("x.doc"), 254.0),
        Err(IoError::UnknownType(_))
    ));
}
