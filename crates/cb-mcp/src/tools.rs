//! The tools offered to agents.

use crate::server::Permissions;
use crate::workspace::{Workspace, layer_for_material};
use cb_cam::{JobStats, Warning};
use cb_core::boxes::{BoxOptions, lay_out, panels};
use cb_core::kurbo::{Affine, BezPath, Point, Rect};
use cb_core::nest::{NestOptions, nest};
use cb_core::shape::scale_around;
use cb_core::trace::{TraceOptions, best_threshold, trace};
use cb_core::{
    BooleanOp, Command, LayerId, NewShape, OffsetCorner, ShapeId, ShapeKind, TextShape, TextSpec,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Read,
    Edit,
    Laser,
    Stop,
}

pub(crate) struct Tool {
    pub name: &'static str,
    pub access: Access,
    description: &'static str,
    /// Properties, then the names of the required ones.
    schema: fn() -> (Value, Value),
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "get_project_info",
        access: Access::Read,
        description: "Name, bed size, machine, pages and number of shapes of the open project.",
        schema: none,
    },
    Tool {
        name: "list_layers",
        access: Access::Read,
        description: "Laser settings of the layers. By default only those in use.",
        schema: || {
            (
                json!({"all": {"type": "boolean", "description": "Include unused layers"}}),
                json!([]),
            )
        },
    },
    Tool {
        name: "list_shapes",
        access: Access::Read,
        description: "Shapes of the current page with their identifier, kind, layer and box.",
        schema: || {
            (
                json!({
                    "layer": layer_schema(),
                    "offset": {"type": "integer", "minimum": 0},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 1000}
                }),
                json!([]),
            )
        },
    },
    Tool {
        name: "measure_bounds",
        access: Access::Read,
        description: "Box around the given shapes, or around the whole page without identifiers.",
        schema: || (json!({"ids": ids_schema()}), json!([])),
    },
    Tool {
        name: "preview_job_stats",
        access: Access::Read,
        description: "Computes the job without running it: cut and travel distances, estimated time, warnings.",
        schema: || (json!({"ids": ids_schema()}), json!([])),
    },
    Tool {
        name: "list_machine_profiles",
        access: Access::Read,
        description: "Known machines. With an id, the full profile and its material settings.",
        schema: || {
            (
                json!({"brand": {"type": "string"}, "id": {"type": "string"}}),
                json!([]),
            )
        },
    },
    Tool {
        name: "laser_status",
        access: Access::Read,
        description: "State of the connected machine, head position and job progress.",
        schema: none,
    },
    Tool {
        name: "add_shape",
        access: Access::Edit,
        description: "Adds a shape. x and y give its center in mm, except for text (start of the baseline) and path (an offset added to the path). Path data uses SVG syntax with Y pointing up.",
        schema: || {
            (
                json!({
                    "type": {"type": "string", "enum": ["rect", "ellipse", "polygon", "path", "text", "qr_code"]},
                    "x": {"type": "number"},
                    "y": {"type": "number"},
                    "width": {"type": "number", "description": "rect, ellipse, qr_code"},
                    "height": {"type": "number", "description": "rect, ellipse; for text, the height of capitals"},
                    "corner_radius": {"type": "number", "description": "rect"},
                    "sides": {"type": "integer", "description": "polygon"},
                    "radius": {"type": "number", "description": "polygon"},
                    "star_ratio": {"type": "number", "description": "polygon: inner over outer radius"},
                    "d": {"type": "string", "description": "path"},
                    "text": {"type": "string", "description": "text, qr_code"},
                    "font": {"type": "string", "description": "text"},
                    "rotation_deg": {"type": "number", "description": "counterclockwise"},
                    "layer": layer_schema(),
                    "name": {"type": "string"}
                }),
                json!(["type"]),
            )
        },
    },
    Tool {
        name: "transform_shapes",
        access: Access::Edit,
        description: "Scales, then rotates, then moves shapes. Scaling and rotation use the center of the selection unless center is given.",
        schema: || {
            (
                json!({
                    "ids": ids_schema(),
                    "dx": {"type": "number"},
                    "dy": {"type": "number"},
                    "rotate_deg": {"type": "number", "description": "counterclockwise"},
                    "scale_x": {"type": "number", "description": "negative values mirror"},
                    "scale_y": {"type": "number"},
                    "center": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}
                }),
                json!(["ids"]),
            )
        },
    },
    Tool {
        name: "delete_shapes",
        access: Access::Edit,
        description: "Deletes shapes.",
        schema: || (json!({"ids": ids_schema()}), json!(["ids"])),
    },
    Tool {
        name: "set_shape_layer",
        access: Access::Edit,
        description: "Moves shapes to another layer.",
        schema: || {
            (
                json!({"ids": ids_schema(), "layer": layer_schema()}),
                json!(["ids", "layer"]),
            )
        },
    },
    Tool {
        name: "update_layer",
        access: Access::Edit,
        description: "Changes laser settings of a layer. Fields left out keep their value. material applies a setting of the current machine profile, given by its position in the list.",
        schema: || {
            let number = json!({"type": "number"});
            (
                json!({
                    "id": layer_schema(),
                    "name": {"type": "string"},
                    "mode": {"type": "string", "enum": ["line", "fill", "offset_fill", "image"]},
                    "speed_mm_per_min": number,
                    "max_power_pct": number,
                    "min_power_pct": number,
                    "passes": {"type": "integer", "minimum": 1},
                    "interval_mm": number,
                    "kerf_mm": number,
                    "overscan_mm": number,
                    "fill_angle_deg": number,
                    "tab_width_mm": number,
                    "z_step_mm": number,
                    "overcut_mm": number,
                    "lead_in_mm": number,
                    "pierce_ms": number,
                    "perforated": {"type": "boolean"},
                    "dash_mm": number,
                    "skip_mm": number,
                    "outline": {"type": "boolean"},
                    "scan_offset_mm": number,
                    "cross_hatch": {"type": "boolean"},
                    "bidirectional": {"type": "boolean"},
                    "output_enabled": {"type": "boolean"},
                    "visible": {"type": "boolean"},
                    "air_assist": {"type": "boolean"},
                    "material": {"type": "integer", "minimum": 0}
                }),
                json!(["id"]),
            )
        },
    },
    Tool {
        name: "boolean_op",
        access: Access::Edit,
        description: "Combines closed shapes into one. difference removes the others from the first identifier.",
        schema: || {
            (
                json!({
                    "op": {"type": "string", "enum": ["weld", "union", "difference", "intersection"]},
                    "ids": ids_schema()
                }),
                json!(["op", "ids"]),
            )
        },
    },
    Tool {
        name: "offset_shapes",
        access: Access::Edit,
        description: "Adds an outline around closed shapes, or inside when the distance is negative.",
        schema: || {
            (
                json!({
                    "ids": ids_schema(),
                    "distance_mm": {"type": "number"},
                    "corner": {"type": "string", "enum": ["round", "miter", "bevel"]},
                    "delete_originals": {"type": "boolean"}
                }),
                json!(["ids", "distance_mm"]),
            )
        },
    },
    Tool {
        name: "trace_image",
        access: Access::Edit,
        description: "Draws the outlines of the dark areas of a picture, as a path to cut or fill. Without a threshold, the best one is chosen.",
        schema: || {
            (
                json!({
                    "id": {"type": "integer", "minimum": 1},
                    "layer": layer_schema(),
                    "threshold": {"type": "integer", "minimum": 0, "maximum": 254},
                    "smoothing": {"type": "number", "minimum": 0, "maximum": 1},
                    "ignore_spots_px": {"type": "number", "minimum": 0},
                    "delete_image": {"type": "boolean"}
                }),
                json!(["id"]),
            )
        },
    },
    Tool {
        name: "add_box",
        access: Access::Edit,
        description: "Adds the panels of a finger-jointed box, laid out side by side.",
        schema: || {
            let mm = json!({"type": "number", "exclusiveMinimum": 0});
            (
                json!({
                    "width_mm": mm, "depth_mm": mm, "height_mm": mm,
                    "thickness_mm": mm, "finger_mm": mm,
                    "tightness_mm": {"type": "number", "minimum": -1, "maximum": 1},
                    "inside": {"type": "boolean", "description": "the sizes are those of the inside"},
                    "lid": {"type": "boolean"},
                    "layer": layer_schema()
                }),
                json!(["width_mm", "depth_mm", "height_mm", "thickness_mm"]),
            )
        },
    },
    Tool {
        name: "nest_shapes",
        access: Access::Edit,
        description: "Packs parts on the bed to save material. Shapes on top of each other move together. Without ids, packs everything.",
        schema: || {
            (
                json!({
                    "ids": ids_schema(),
                    "spacing_mm": {"type": "number", "minimum": 0},
                    "margin_mm": {"type": "number", "minimum": 0},
                    "rotate": {"type": "boolean"}
                }),
                json!([]),
            )
        },
    },
    Tool {
        name: "undo",
        access: Access::Edit,
        description: "Reverts the last change, whoever made it.",
        schema: none,
    },
    Tool {
        name: "redo",
        access: Access::Edit,
        description: "Applies again the last reverted change.",
        schema: none,
    },
    Tool {
        name: "export_gcode",
        access: Access::Edit,
        description: "Returns the G-code of the job. Long programs are cut after max_lines.",
        schema: || {
            (
                json!({
                    "ids": ids_schema(),
                    "max_lines": {"type": "integer", "minimum": 1, "maximum": 100000}
                }),
                json!([]),
            )
        },
    },
    Tool {
        name: "apply_machine_profile",
        access: Access::Edit,
        description: "Uses the bed size and controller settings of a machine.",
        schema: || (json!({"id": {"type": "string"}}), json!(["id"])),
    },
    Tool {
        name: "save_project",
        access: Access::Edit,
        description: "Saves the project to the file it was opened from.",
        schema: none,
    },
    Tool {
        name: "laser_jog",
        access: Access::Laser,
        description: "Moves the head by a distance in bed directions, laser off.",
        schema: || {
            (
                json!({
                    "dx": {"type": "number"},
                    "dy": {"type": "number"},
                    "speed_mm_min": {"type": "number"}
                }),
                json!([]),
            )
        },
    },
    Tool {
        name: "laser_start_job",
        access: Access::Laser,
        description: "Runs the job on the connected machine. The laser will burn. Someone must be watching the machine.",
        schema: || (json!({"ids": ids_schema()}), json!([])),
    },
    Tool {
        name: "laser_stop",
        access: Access::Stop,
        description: "Stops the machine and turns the laser off.",
        schema: none,
    },
];

fn none() -> (Value, Value) {
    (json!({}), json!([]))
}

fn ids_schema() -> Value {
    json!({"type": "array", "items": {"type": "integer", "minimum": 1}, "description": "Shape identifiers"})
}

fn layer_schema() -> Value {
    json!({"type": "string", "pattern": "^(L([01][0-9]|2[0-3])|G[12])$", "description": "L00 to L23, G1 or G2"})
}

pub(crate) fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

pub(crate) fn list(permissions: Permissions) -> Vec<Value> {
    TOOLS
        .iter()
        .filter(|t| permissions.allows(t.access))
        .map(|t| {
            let (properties, required) = (t.schema)();
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false,
                },
                "annotations": {
                    "readOnlyHint": t.access == Access::Read,
                    "destructiveHint": matches!(t.access, Access::Laser) || t.name == "delete_shapes",
                },
            })
        })
        .collect()
}

type Answer = Result<Value, String>;

fn arguments<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| format!("invalid arguments: {e}"))
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ids {
    #[serde(default)]
    ids: Vec<ShapeId>,
}

impl Ids {
    fn some(self) -> Option<Vec<ShapeId>> {
        (!self.ids.is_empty()).then_some(self.ids)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

pub(crate) fn run(name: &str, args: Value, w: &mut Workspace) -> Answer {
    w.controller.update();
    match name {
        "get_project_info" => {
            let Nothing {} = arguments(args)?;
            Ok(project_info(w))
        }
        "list_layers" => list_layers(arguments(args)?, w),
        "list_shapes" => list_shapes(&arguments(args)?, w),
        "measure_bounds" => {
            let Ids { ids } = arguments(args)?;
            check_ids(w, &ids)?;
            Ok(json!({"bounds": w.project.bounds(&ids).map(rect_json)}))
        }
        "preview_job_stats" => job_stats(arguments(args)?, w),
        "list_machine_profiles" => profiles(&arguments(args)?, w),
        "add_shape" => add_shape(arguments(args)?, w),
        "transform_shapes" => transform(arguments(args)?, w),
        "delete_shapes" => {
            let Ids { ids } = arguments(args)?;
            execute(w, Command::DeleteShapes { ids })
        }
        "set_shape_layer" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                ids: Vec<ShapeId>,
                layer: LayerId,
            }
            let Args { ids, layer } = arguments(args)?;
            execute(w, Command::SetShapeLayer { ids, layer })
        }
        "update_layer" => update_layer(args, w),
        "boolean_op" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                op: BooleanOp,
                ids: Vec<ShapeId>,
            }
            let Args { op, ids } = arguments(args)?;
            execute(w, Command::Boolean { op, ids })
        }
        "offset_shapes" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                ids: Vec<ShapeId>,
                distance_mm: f64,
                #[serde(default)]
                corner: OffsetCorner,
                #[serde(default)]
                delete_originals: bool,
            }
            let a: Args = arguments(args)?;
            execute(
                w,
                Command::OffsetShapes {
                    ids: a.ids,
                    distance_mm: a.distance_mm,
                    corner: a.corner,
                    delete_originals: a.delete_originals,
                },
            )
        }
        "trace_image" => trace_image(&arguments(args)?, w),
        "add_box" => add_box(&arguments(args)?, w),
        "nest_shapes" => nest_shapes(&arguments(args)?, w),
        "undo" => {
            let Nothing {} = arguments(args)?;
            Ok(json!({"changed": w.undo()}))
        }
        "redo" => {
            let Nothing {} = arguments(args)?;
            Ok(json!({"changed": w.redo()}))
        }
        "export_gcode" => export_gcode(arguments(args)?, w),
        "apply_machine_profile" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Args {
                id: String,
            }
            let Args { id } = arguments(args)?;
            w.apply_profile(&id)?;
            Ok(project_info(w))
        }
        "save_project" => {
            let Nothing {} = arguments(args)?;
            let path = w
                .path
                .clone()
                .ok_or("the project has no file yet: the user has to save it once")?;
            w.save_to(path).map_err(text)?;
            Ok(json!({"saved": true}))
        }
        "laser_status" => {
            let Nothing {} = arguments(args)?;
            Ok(laser_status(w))
        }
        "laser_jog" => jog(&arguments(args)?, w),
        "laser_start_job" => {
            let gcode = w.gcode(arguments::<Ids>(args)?.some()).map_err(text)?;
            w.controller.start_job(&gcode).map_err(text)?;
            Ok(laser_status(w))
        }
        "laser_stop" => {
            let Nothing {} = arguments(args)?;
            w.controller.stop().map_err(text)?;
            Ok(json!({"stopping": true}))
        }
        _ => Err(format!("unknown tool '{name}'")),
    }
}

fn execute(w: &mut Workspace, command: Command) -> Answer {
    let outcome = w.execute(command).map_err(text)?;
    Ok(json!({"created": outcome.created}))
}

fn check_ids(w: &Workspace, ids: &[ShapeId]) -> Result<(), String> {
    match ids.iter().find(|id| w.project.shape(**id).is_none()) {
        Some(id) => Err(format!("shape {id} does not exist on this page")),
        None => Ok(()),
    }
}

fn rect_json(r: Rect) -> Value {
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    json!({
        "x_min": round(r.x0), "y_min": round(r.y0),
        "x_max": round(r.x1), "y_max": round(r.y1),
        "width": round(r.width()), "height": round(r.height()),
    })
}

fn project_info(w: &Workspace) -> Value {
    let p = &w.project;
    json!({
        "name": p.name,
        "notes": p.notes,
        "bed": p.bed,
        "machine": p.machine,
        "pages": p.pages.iter().map(|page| json!({"name": page.name, "shapes": page.shapes.len()})).collect::<Vec<_>>(),
        "active_page": p.active_page,
        "modified": w.is_modified(),
        "can_undo": w.registry.can_undo(),
        "can_redo": w.registry.can_redo(),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListLayers {
    #[serde(default)]
    all: bool,
}

fn list_layers(args: ListLayers, w: &Workspace) -> Answer {
    let used: Vec<LayerId> = w
        .project
        .shapes()
        .iter()
        .flat_map(|s| s.leaves())
        .map(|l| l.shape.layer)
        .collect();
    let layers: Vec<_> = w
        .project
        .layers
        .iter()
        .filter(|l| args.all || used.contains(&l.id))
        .collect();
    Ok(json!({"layers": layers}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListShapes {
    layer: Option<LayerId>,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

fn kind_name(kind: &ShapeKind) -> &'static str {
    match kind {
        ShapeKind::Rect { .. } => "rect",
        ShapeKind::Ellipse { .. } => "ellipse",
        ShapeKind::Polygon { .. } => "polygon",
        ShapeKind::Path { .. } => "path",
        ShapeKind::Text(_) => "text",
        ShapeKind::Image(_) => "image",
        ShapeKind::Group { .. } => "group",
    }
}

fn list_shapes(args: &ListShapes, w: &Workspace) -> Answer {
    let matching: Vec<_> = w
        .project
        .shapes()
        .iter()
        .filter(|s| args.layer.is_none_or(|l| l == s.layer))
        .collect();
    let shapes: Vec<Value> = matching
        .iter()
        .skip(args.offset)
        .take(args.limit.unwrap_or(200).min(1000))
        .map(|s| {
            let mut item = json!({
                "id": s.id,
                "type": kind_name(&s.kind),
                "layer": s.layer,
                "bounds": rect_json(s.bounding_box()),
            });
            if !s.name.is_empty() {
                item["name"] = s.name.as_str().into();
            }
            if let ShapeKind::Text(t) = &s.kind {
                item["text"] = t.spec.text.as_str().into();
            }
            item
        })
        .collect();
    Ok(json!({"total": matching.len(), "shapes": shapes}))
}

fn job_stats(args: Ids, w: &Workspace) -> Answer {
    check_ids(w, &args.ids)?;
    let (toolpath, options) = w.toolpath(args.some()).map_err(text)?;
    let stats = JobStats::compute(&toolpath, &options);
    let warnings: Vec<String> = toolpath
        .warnings
        .iter()
        .map(|w| match w {
            Warning::OutsideBed => "part of the job is outside the bed".to_owned(),
            Warning::LongerThanTurn => {
                "the drawing is longer than one turn of the rotary".to_owned()
            }
            Warning::OpenLinesIgnored(l) => format!("open lines of layer {l} cannot be filled"),
        })
        .collect();
    Ok(json!({
        "stats": stats,
        "bounds": toolpath.burn_bounds().map(rect_json),
        "warnings": warnings,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListProfiles {
    brand: Option<String>,
    id: Option<String>,
}

fn profiles(args: &ListProfiles, w: &Workspace) -> Answer {
    if let Some(id) = &args.id {
        let profile = w
            .catalog
            .get(id)
            .ok_or_else(|| format!("unknown machine profile '{id}'"))?;
        return Ok(json!({"profile": profile}));
    }
    let list: Vec<Value> = w
        .catalog
        .profiles
        .iter()
        .filter(|p| {
            args.brand
                .as_ref()
                .is_none_or(|b| p.brand.eq_ignore_ascii_case(b))
        })
        .map(|p| {
            json!({
                "id": p.id, "brand": p.brand, "model": p.model,
                "optical_power_w": p.optical_power_w, "wavelength_nm": p.wavelength_nm,
                "bed_mm": [p.bed_width_mm, p.bed_height_mm],
                "confidence": p.confidence,
            })
        })
        .collect();
    Ok(json!({"profiles": list}))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum NewKind {
    Rect,
    Ellipse,
    Polygon,
    Path,
    Text,
    QrCode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddShape {
    r#type: NewKind,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    width: Option<f64>,
    height: Option<f64>,
    #[serde(default)]
    corner_radius: f64,
    sides: Option<u32>,
    radius: Option<f64>,
    star_ratio: Option<f64>,
    d: Option<String>,
    text: Option<String>,
    font: Option<String>,
    #[serde(default)]
    rotation_deg: f64,
    layer: Option<LayerId>,
    #[serde(default)]
    name: String,
}

fn add_shape(a: AddShape, w: &mut Workspace) -> Answer {
    let need = |value: Option<f64>, name: &str| value.ok_or_else(|| format!("{name} is missing"));
    let words = |value: Option<String>| value.ok_or_else(|| "text is missing".to_owned());
    let kind = match a.r#type {
        NewKind::Rect => ShapeKind::Rect {
            width: need(a.width, "width")?,
            height: need(a.height, "height")?,
            corner_radius: a.corner_radius,
        },
        NewKind::Ellipse => ShapeKind::Ellipse {
            rx: need(a.width, "width")? / 2.0,
            ry: need(a.height, "height")? / 2.0,
        },
        NewKind::Polygon => ShapeKind::Polygon {
            sides: a.sides.ok_or("sides is missing")?,
            radius: need(a.radius, "radius")?,
            star_ratio: a.star_ratio,
        },
        NewKind::Path => ShapeKind::Path {
            path: BezPath::from_svg(&a.d.ok_or("d is missing")?).map_err(text)?,
        },
        NewKind::Text => {
            let mut spec = TextSpec {
                text: words(a.text)?,
                ..TextSpec::default()
            };
            spec.height_mm = a.height.unwrap_or(spec.height_mm);
            spec.font_family = a.font.unwrap_or(spec.font_family);
            ShapeKind::Text(TextShape {
                spec,
                outline: BezPath::new(),
            })
        }
        NewKind::QrCode => ShapeKind::Path {
            path: cb_core::qr::qr_path(&words(a.text)?, need(a.width, "width")?).map_err(text)?,
        },
    };
    let place = Affine::translate((a.x, a.y)) * Affine::rotate(a.rotation_deg.to_radians());
    let mut shape = NewShape::new(a.layer.unwrap_or(LayerId::DEFAULT), kind);
    shape.name = a.name;
    shape.transform = place.as_coeffs();
    execute(w, Command::add(shape))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transform {
    ids: Vec<ShapeId>,
    #[serde(default)]
    dx: f64,
    #[serde(default)]
    dy: f64,
    #[serde(default)]
    rotate_deg: f64,
    scale_x: Option<f64>,
    scale_y: Option<f64>,
    center: Option<[f64; 2]>,
}

fn transform(a: Transform, w: &mut Workspace) -> Answer {
    check_ids(w, &a.ids)?;
    if a.ids.is_empty() {
        return Err("ids is empty".into());
    }
    let center = match a.center {
        Some([x, y]) => Point::new(x, y),
        None => w.project.bounds(&a.ids).ok_or("nothing to move")?.center(),
    };
    let affine = Affine::translate((a.dx, a.dy))
        * Affine::rotate_about(a.rotate_deg.to_radians(), center)
        * scale_around(center, a.scale_x.unwrap_or(1.0), a.scale_y.unwrap_or(1.0));
    execute(w, Command::transform(a.ids, affine))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TraceImage {
    id: ShapeId,
    layer: Option<LayerId>,
    threshold: Option<u8>,
    smoothing: Option<f64>,
    ignore_spots_px: Option<f64>,
    #[serde(default)]
    delete_image: bool,
}

fn trace_image(a: &TraceImage, w: &mut Workspace) -> Answer {
    let shape = w.project.shape(a.id).ok_or("this shape does not exist")?;
    let ShapeKind::Image(image) = &shape.kind else {
        return Err("this shape is not a picture".into());
    };
    let base = TraceOptions::default();
    let options = TraceOptions {
        threshold: a.threshold.unwrap_or_else(|| best_threshold(image)),
        smoothing: a.smoothing.unwrap_or(base.smoothing),
        speckle_px: a.ignore_spots_px.unwrap_or(base.speckle_px),
    };
    let path = trace(image, &options).map_err(text)?;
    let layer = a.layer.unwrap_or(LayerId::DEFAULT);
    let mut traced = NewShape::path(layer, path);
    traced.transform = shape.transform;
    execute(w, Command::traced(a.id, traced, a.delete_image))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddBox {
    width_mm: f64,
    depth_mm: f64,
    height_mm: f64,
    thickness_mm: f64,
    finger_mm: Option<f64>,
    #[serde(default)]
    tightness_mm: f64,
    #[serde(default)]
    inside: bool,
    lid: Option<bool>,
    layer: Option<LayerId>,
}

fn add_box(a: &AddBox, w: &mut Workspace) -> Answer {
    let options = BoxOptions {
        width_mm: a.width_mm,
        depth_mm: a.depth_mm,
        height_mm: a.height_mm,
        thickness_mm: a.thickness_mm,
        finger_mm: a.finger_mm.unwrap_or(BoxOptions::default().finger_mm),
        tightness_mm: a.tightness_mm,
        inside: a.inside,
        lid: a.lid.unwrap_or(true),
    };
    let panels = panels(&options).map_err(text)?;
    let layer = a.layer.unwrap_or(LayerId::DEFAULT);
    let name = |side| format!("{side:?}");
    execute(w, lay_out(&panels, &w.project.bed, layer, name))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nest {
    #[serde(default)]
    ids: Vec<ShapeId>,
    spacing_mm: Option<f64>,
    margin_mm: Option<f64>,
    rotate: Option<bool>,
}

fn nest_shapes(a: &Nest, w: &mut Workspace) -> Answer {
    let base = NestOptions::default();
    let options = NestOptions {
        spacing_mm: a.spacing_mm.unwrap_or(base.spacing_mm),
        margin_mm: a.margin_mm.unwrap_or(base.margin_mm),
        rotate: a.rotate.unwrap_or(base.rotate),
    };
    let nesting = nest(&w.project, &a.ids, &options).map_err(text)?;
    w.execute(nesting.command).map_err(text)?;
    Ok(json!({"parts": nesting.parts, "outside_the_bed": nesting.outside}))
}

fn update_layer(args: Value, w: &mut Workspace) -> Answer {
    let Value::Object(mut fields) = args else {
        return Err("invalid arguments".into());
    };
    let id: LayerId = arguments(fields.remove("id").ok_or("id is missing")?)?;
    let mut layer = w.project.layer(id).ok_or("unknown layer")?.clone();
    if let Some(index) = fields.remove("material") {
        let index: usize = arguments(index)?;
        let profile = w.profile().ok_or("no machine profile is selected")?;
        let setting = profile
            .materials
            .get(index)
            .ok_or("this material setting does not exist")?;
        layer = layer_for_material(&layer, setting);
    }
    let mut merged = serde_json::to_value(&layer).map_err(text)?;
    for (key, value) in fields {
        match merged.get_mut(&key) {
            Some(slot) if key != "color" => *slot = value,
            _ => return Err(format!("invalid arguments: unknown field '{key}'")),
        }
    }
    let layer = arguments(merged)?;
    execute(w, Command::UpdateLayer { layer })?;
    Ok(json!({"layer": w.project.layer(id)}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportGcode {
    #[serde(default)]
    ids: Vec<ShapeId>,
    max_lines: Option<usize>,
}

fn export_gcode(a: ExportGcode, w: &Workspace) -> Answer {
    check_ids(w, &a.ids)?;
    let only = (!a.ids.is_empty()).then_some(a.ids);
    let gcode = w.gcode(only).map_err(text)?;
    let total = gcode.lines().count();
    let limit = a.max_lines.unwrap_or(5000).min(100_000);
    let kept: Vec<&str> = gcode.lines().take(limit).collect();
    Ok(json!({
        "total_lines": total,
        "complete": kept.len() == total,
        "gcode": kept.join("\n"),
    }))
}

fn laser_status(w: &Workspace) -> Value {
    let c = &w.controller;
    let position = c.position().map(|[x, y]| {
        let p = w.job_options(None).to_bed(Point::new(x, y));
        json!({"x": p.x, "y": p.y})
    });
    json!({
        "state": format!("{:?}", c.state()),
        "simulated": c.is_simulated(),
        "head_on_bed": position,
        "job": {"done_lines": c.progress().done, "total_lines": c.progress().total},
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Jog {
    #[serde(default)]
    dx: f64,
    #[serde(default)]
    dy: f64,
    speed_mm_min: Option<f64>,
}

fn jog(a: &Jog, w: &mut Workspace) -> Answer {
    let options = w.job_options(None);
    let (sx, sy) = options.axis_signs();
    let sy = sy * options.y_scale();
    let speed = a
        .speed_mm_min
        .unwrap_or(3000.0)
        .min(w.settings.max_speed_mm_min);
    w.controller
        .jog_by(a.dx * sx, a.dy * sy, speed)
        .map_err(text)?;
    Ok(laser_status(w))
}
