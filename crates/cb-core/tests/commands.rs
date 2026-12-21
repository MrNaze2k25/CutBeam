use cb_core::kurbo::Rect;
use cb_core::*;

struct Desk {
    project: Project,
    registry: CommandRegistry,
}

impl Desk {
    fn new() -> Self {
        Self {
            project: Project::default(),
            registry: CommandRegistry::default(),
        }
    }

    fn run(&mut self, command: Command) -> Vec<ShapeId> {
        self.registry
            .execute(&mut self.project, command)
            .unwrap()
            .created
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) -> ShapeId {
        self.run(Command::add(NewShape::rect(LayerId::DEFAULT, x, y, w, h)))[0]
    }

    fn bounds(&self, id: ShapeId) -> Rect {
        self.project.bounds(&[id]).unwrap()
    }

    fn area(&self, id: ShapeId) -> f64 {
        self.project.shape(id).unwrap().region().area()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-2
}

/// Every command, undone, gives back the starting project, and redone gives
/// back the same result.
#[test]
fn every_command_undoes_and_redoes_exactly() {
    let mut desk = Desk::new();
    let a = desk.rect(0.0, 0.0, 20.0, 20.0);
    let b = desk.rect(10.0, 5.0, 20.0, 20.0);
    let c = desk.rect(50.0, 50.0, 5.0, 5.0);
    let g = {
        let x = desk.rect(80.0, 0.0, 5.0, 5.0);
        let y = desk.rect(90.0, 0.0, 5.0, 5.0);
        desk.run(Command::Group { ids: vec![x, y] })[0]
    };
    let mut layer = CutLayer::new(LayerId::Cut(3));
    layer.mode = CutMode::OffsetFill;
    let commands = vec![
        Command::add(NewShape::new(
            LayerId::Guide1,
            ShapeKind::Ellipse { rx: 3.0, ry: 4.0 },
        )),
        Command::DeleteShapes { ids: vec![a, c] },
        Command::translate(vec![a, b], 5.0, -3.0),
        Command::SetShapeKind {
            id: a,
            kind: ShapeKind::Ellipse { rx: 1.0, ry: 2.0 },
        },
        Command::RenameShape {
            id: a,
            name: "door".into(),
        },
        Command::SetShapeLayer {
            ids: vec![g],
            layer: LayerId::Cut(7),
        },
        Command::UpdateLayer { layer },
        Command::Group { ids: vec![a, b] },
        Command::Ungroup { ids: vec![g] },
        Command::ConvertToPath { ids: vec![a, b, c] },
        Command::Boolean {
            op: BooleanOp::Weld,
            ids: vec![a, b],
        },
        Command::OffsetShapes {
            ids: vec![a],
            distance_mm: 2.0,
            corner: OffsetCorner::Miter,
            delete_originals: true,
        },
        Command::GridArray {
            ids: vec![a],
            columns: 3,
            rows: 2,
            gap_x_mm: 1.0,
            gap_y_mm: 1.0,
        },
        Command::CircularArray {
            ids: vec![a],
            count: 6,
            center: [100.0, 100.0],
            total_angle_deg: 360.0,
            rotate_copies: true,
        },
        Command::Align {
            ids: vec![a, b, c],
            mode: AlignMode::Top,
        },
        Command::Distribute {
            ids: vec![a, b, c],
            axis: Axis::X,
        },
        Command::Reorder {
            ids: vec![a],
            order: StackOrder::Front,
        },
        Command::SetTabs {
            id: a,
            tabs: vec![[0.0, 10.0]],
        },
        Command::SetBed {
            bed: BedConfig {
                width_mm: 600.0,
                height_mm: 600.0,
                origin: Origin::Center,
            },
            machine: Some("x".into()),
        },
        Command::AddPage {
            name: "back".into(),
        },
        Command::RenamePage {
            index: 0,
            name: "front".into(),
        },
        Command::SetVariables {
            variables: VariableData {
                serial: 42,
                ..VariableData::default()
            },
        },
        Command::SetProjectInfo {
            name: "box".into(),
            notes: "birch".into(),
        },
        Command::Batch {
            commands: vec![
                Command::translate(vec![a], 1.0, 1.0),
                Command::DeleteShapes { ids: vec![b] },
            ],
        },
    ];
    for command in commands {
        // Commands must survive JSON, for replay and for the MCP server.
        let json = serde_json::to_string(&command).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), command);

        let before = desk.project.clone();
        desk.run(command.clone());
        let after = desk.project.clone();
        assert_ne!(before, after, "{json}");
        assert!(desk.registry.undo(&mut desk.project));
        assert_eq!(desk.project, before, "{json}");
        assert!(desk.registry.redo(&mut desk.project));
        assert_eq!(desk.project, after, "{json}");
        assert!(desk.registry.undo(&mut desk.project));
    }
}

#[test]
fn failed_commands_change_nothing() {
    let mut desk = Desk::new();
    let a = desk.rect(0.0, 0.0, 10.0, 10.0);
    let before = desk.project.clone();
    let revision = desk.registry.revision();
    let missing = ShapeId(999);
    let cases = [
        (
            Command::DeleteShapes { ids: vec![missing] },
            CommandError::UnknownShape(missing),
        ),
        (
            Command::DeleteShapes { ids: vec![] },
            CommandError::NothingSelected,
        ),
        (
            Command::Boolean {
                op: BooleanOp::Union,
                ids: vec![a],
            },
            CommandError::NotEnoughShapes(2),
        ),
        (
            Command::OffsetShapes {
                ids: vec![a],
                distance_mm: -6.0,
                corner: OffsetCorner::Round,
                delete_originals: true,
            },
            CommandError::EmptyResult,
        ),
        (
            Command::TransformShapes {
                ids: vec![a],
                matrix: [0.0; 6],
            },
            CommandError::Shape(ShapeError::Transform),
        ),
        (
            Command::GridArray {
                ids: vec![a],
                columns: u32::MAX,
                rows: u32::MAX,
                gap_x_mm: 0.0,
                gap_y_mm: 0.0,
            },
            CommandError::BadValue("number of copies"),
        ),
        (Command::RemovePage { index: 0 }, CommandError::LastPage),
        (
            Command::SelectPage { index: 4 },
            CommandError::UnknownPage(4),
        ),
        (
            // The first half works, the second fails: nothing must remain.
            Command::Batch {
                commands: vec![
                    Command::translate(vec![a], 5.0, 5.0),
                    Command::DeleteShapes { ids: vec![missing] },
                ],
            },
            CommandError::UnknownShape(missing),
        ),
    ];
    for (command, expected) in cases {
        let error = desk
            .registry
            .execute(&mut desk.project, command)
            .unwrap_err();
        assert_eq!(error, expected);
        assert_eq!(desk.project, before);
        assert_eq!(desk.registry.revision(), revision);
    }
}

#[test]
fn drag_steps_merge_into_one_undo() {
    let mut desk = Desk::new();
    let a = desk.rect(0.0, 0.0, 10.0, 10.0);
    let before = desk.project.clone();
    for _ in 0..20 {
        desk.registry
            .execute_in_gesture(&mut desk.project, Command::translate(vec![a], 1.0, 0.0), 1)
            .unwrap();
    }
    assert!(close(desk.bounds(a).x0, 20.0));
    desk.registry.undo(&mut desk.project);
    assert_eq!(desk.project, before);
}

#[test]
fn boolean_areas() {
    for (op, area) in [
        (BooleanOp::Weld, 700.0),
        (BooleanOp::Union, 700.0),
        (BooleanOp::Difference, 300.0),
        (BooleanOp::Intersection, 100.0),
    ] {
        let mut desk = Desk::new();
        let a = desk.rect(0.0, 0.0, 20.0, 20.0);
        let b = desk.rect(10.0, 10.0, 20.0, 20.0);
        let made = desk.run(Command::Boolean {
            op,
            ids: vec![a, b],
        });
        assert_eq!(desk.project.shapes().len(), 1);
        assert!(close(desk.area(made[0]), area), "{op:?}");
    }
}

#[test]
fn difference_cuts_the_first_selected_shape() {
    let mut desk = Desk::new();
    let hole = desk.rect(5.0, 5.0, 5.0, 5.0);
    let plate = desk.rect(0.0, 0.0, 20.0, 20.0);
    let made = desk.run(Command::Boolean {
        op: BooleanOp::Difference,
        ids: vec![plate, hole],
    });
    assert!(close(desk.area(made[0]), 375.0));
}

#[test]
fn arrays_place_copies() {
    let mut desk = Desk::new();
    let a = desk.rect(0.0, 0.0, 10.0, 10.0);
    let made = desk.run(Command::GridArray {
        ids: vec![a],
        columns: 3,
        rows: 2,
        gap_x_mm: 2.0,
        gap_y_mm: 5.0,
    });
    assert_eq!(made.len(), 5);
    let all = desk.project.bounds(&[]).unwrap();
    assert!(close(all.width(), 34.0) && close(all.height(), 25.0));

    let mut desk = Desk::new();
    let a = desk.rect(45.0, -5.0, 10.0, 10.0);
    desk.run(Command::CircularArray {
        ids: vec![a],
        count: 4,
        center: [0.0, 0.0],
        total_angle_deg: 360.0,
        rotate_copies: true,
    });
    let all = desk.project.bounds(&[]).unwrap();
    assert_eq!(desk.project.shapes().len(), 4);
    assert!(close(all.x0, -55.0) && close(all.y1, 55.0));
}

#[test]
fn align_and_distribute() {
    let mut desk = Desk::new();
    let ids = vec![
        desk.rect(0.0, 0.0, 10.0, 10.0),
        desk.rect(12.0, 7.0, 10.0, 20.0),
        desk.rect(70.0, 3.0, 10.0, 5.0),
    ];
    desk.run(Command::Distribute {
        ids: ids.clone(),
        axis: Axis::X,
    });
    assert!(close(desk.bounds(ids[1]).x0, 35.0));
    desk.run(Command::Align {
        ids: ids.clone(),
        mode: AlignMode::Bottom,
    });
    assert!(ids.iter().all(|id| close(desk.bounds(*id).y0, 0.0)));
    desk.run(Command::Align {
        ids,
        mode: AlignMode::BedCenter,
    });
    let center = desk.project.bounds(&[]).unwrap().center();
    assert!(close(center.x, 150.0) && close(center.y, 100.0));
}

#[test]
fn group_keeps_geometry_through_a_round_trip() {
    let mut desk = Desk::new();
    let a = desk.rect(0.0, 0.0, 10.0, 10.0);
    let b = desk.rect(20.0, 0.0, 10.0, 10.0);
    let g = desk.run(Command::Group { ids: vec![a, b] })[0];
    desk.run(Command::translate(vec![g], 5.0, 5.0));
    let parts = desk.run(Command::Ungroup { ids: vec![g] });
    assert_eq!(parts.len(), 2);
    assert!(close(desk.bounds(parts[1]).x0, 25.0));
}

#[test]
fn history_is_bounded() {
    let mut project = Project::default();
    let mut registry = CommandRegistry::new(3);
    for i in 0..10 {
        let shape = NewShape::rect(LayerId::DEFAULT, f64::from(i), 0.0, 1.0, 1.0);
        registry.execute(&mut project, Command::add(shape)).unwrap();
    }
    let undone = std::iter::from_fn(|| registry.undo(&mut project).then_some(())).count();
    assert_eq!(undone, 3);
    assert_eq!(project.shapes().len(), 7);
}

#[test]
fn sanitize_repairs_ids_and_layers() {
    let mut desk = Desk::new();
    desk.rect(0.0, 0.0, 1.0, 1.0);
    let mut project = desk.project.clone();
    project.layers.truncate(2);
    let twin = project.pages[0].shapes[0].clone();
    project.pages[0].shapes.push(twin);
    project.active_page = 9;
    let project = project.sanitize().unwrap();
    assert_eq!(project.layers.len(), 26);
    assert_eq!(project.active_page, 0);
    assert_ne!(project.shapes()[0].id, project.shapes()[1].id);
    let mut broken = Project::default();
    broken.bed.width_mm = f64::NAN;
    assert!(broken.sanitize().is_err());
}
