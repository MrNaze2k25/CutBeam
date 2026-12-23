use cb_controller::{Catalog, ControllerState, Simulator};
use cb_mcp::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const EDIT: Permissions = Permissions {
    edit: true,
    laser: false,
};

struct Client {
    server: McpServer,
    workspace: SharedWorkspace,
}

impl Client {
    fn new(permissions: Permissions) -> Self {
        let workspace = SharedWorkspace::new(Workspace::new(
            cb_core::Project::default(),
            cb_mcp::JobSettings::default(),
            Catalog::built_in(),
        ));
        Self {
            server: McpServer::new(workspace.clone(), permissions),
            workspace,
        }
    }

    fn ask(&self, method: &str, params: Value) -> Value {
        let message = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        let answer: Value =
            serde_json::from_str(&self.server.handle_text(&message.to_string()).unwrap()).unwrap();
        assert_eq!(answer["jsonrpc"], "2.0");
        assert_eq!(answer["id"], 7);
        answer
    }

    fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let answer = self.ask("tools/call", json!({"name": tool, "arguments": arguments}));
        let result = &answer["result"];
        if result["isError"] == json!(false) {
            Ok(result["structuredContent"].clone())
        } else {
            Err(result["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned())
        }
    }

    fn tools(&self) -> Vec<String> {
        self.ask("tools/list", json!({}))["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                assert_eq!(t["inputSchema"]["type"], "object");
                assert!(!t["description"].as_str().unwrap().is_empty());
                t["name"].as_str().unwrap().to_owned()
            })
            .collect()
    }
}

#[test]
fn initialize_negotiates_the_version() {
    let c = Client::new(EDIT);
    for (asked, given) in [
        ("2025-06-18", "2025-06-18"),
        ("2024-11-05", "2024-11-05"),
        ("1999-01-01", "2025-11-25"),
    ] {
        let answer = c.ask(
            "initialize",
            json!({"protocolVersion": asked, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
        );
        assert_eq!(answer["result"]["protocolVersion"], given);
        assert_eq!(answer["result"]["serverInfo"]["name"], "cutbeam");
        assert!(answer["result"]["capabilities"]["tools"].is_object());
    }
    let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert_eq!(c.server.handle_text(note), None);
    assert_eq!(c.ask("ping", json!({}))["result"], json!({}));
}

#[test]
fn stateless_requests_work_without_initialize() {
    let c = Client::new(EDIT);
    let meta = |v: &str| json!({"_meta": {"io.modelcontextprotocol/protocolVersion": v}});
    let found = c.ask("server/discover", meta("2026-07-28"));
    assert_eq!(found["result"]["resultType"], "complete");
    assert_eq!(found["result"]["supportedVersions"][0], "2026-07-28");
    let list = c.ask("tools/list", meta("2026-07-28"));
    assert_eq!(list["result"]["ttlMs"], 0);
    assert_eq!(list["result"]["cacheScope"], "private");
    let old = c.ask("tools/list", meta("1900-01-01"));
    assert_eq!(old["error"]["code"], -32022);
    assert_eq!(old["error"]["data"]["requested"], "1900-01-01");
}

#[test]
fn malformed_messages_get_standard_errors() {
    let c = Client::new(EDIT);
    let code = |text: &str| -> i64 {
        let answer: Value = serde_json::from_str(&c.server.handle_text(text).unwrap()).unwrap();
        answer["error"]["code"].as_i64().unwrap()
    };
    assert_eq!(code("{nope"), -32700);
    assert_eq!(code("[]"), -32600);
    assert_eq!(code(r#"{"id":1,"method":"ping"}"#), -32600);
    assert_eq!(code(r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#), -32600);
    assert_eq!(code(r#"{"jsonrpc":"2.0","id":1,"method":"nope"}"#), -32601);
    assert_eq!(
        code(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"nope"}}"#),
        -32602
    );
    assert_eq!(
        code(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"undo","arguments":3}}"#
        ),
        -32602
    );
}

#[test]
fn add_shape_then_undo() {
    let c = Client::new(EDIT);
    let made = c
        .call(
            "add_shape",
            json!({"type": "rect", "x": 50, "y": 40, "width": 20, "height": 10, "layer": "L03"}),
        )
        .unwrap();
    let id = &made["created"][0];
    let shapes = c.call("list_shapes", json!({})).unwrap();
    assert_eq!(shapes["total"], 1);
    assert_eq!(shapes["shapes"][0]["layer"], "L03");
    assert_eq!(shapes["shapes"][0]["bounds"]["x_min"], 40.0);
    c.call(
        "transform_shapes",
        json!({"ids": [id], "dx": 5, "rotate_deg": 90}),
    )
    .unwrap();
    let bounds = c.call("measure_bounds", json!({"ids": [id]})).unwrap();
    assert_eq!(bounds["bounds"]["width"], 10.0);
    assert_eq!(bounds["bounds"]["x_min"], 50.0);
    // The interface sees the same project and the same history.
    assert_eq!(c.workspace.lock().project.shapes().len(), 1);
    assert_eq!(c.call("undo", json!({})).unwrap()["changed"], true);
    assert_eq!(c.call("undo", json!({})).unwrap()["changed"], true);
    assert_eq!(c.call("undo", json!({})).unwrap()["changed"], false);
    assert!(c.workspace.lock().project.shapes().is_empty());
    assert_eq!(c.call("redo", json!({})).unwrap()["changed"], true);
    assert_eq!(c.workspace.lock().project.shapes().len(), 1);
}

#[test]
fn a_whole_job_through_tools() {
    let c = Client::new(EDIT);
    c.call(
        "apply_machine_profile",
        json!({"id": "sculpfun-s30-ultra-22w"}),
    )
    .unwrap();
    let info = c.call("get_project_info", json!({})).unwrap();
    assert_eq!(info["bed"]["width_mm"], 600.0);
    let add = |args: Value| c.call("add_shape", args).unwrap()["created"][0].clone();
    let a = add(json!({"type": "rect", "x": 100, "y": 100, "width": 20, "height": 20}));
    let b = add(json!({"type": "ellipse", "x": 110, "y": 100, "width": 10, "height": 10}));
    let cut = c
        .call("boolean_op", json!({"op": "difference", "ids": [a, b]}))
        .unwrap()["created"][0]
        .clone();
    c.call("offset_shapes", json!({"ids": [cut], "distance_mm": 2}))
        .unwrap();
    let layer = c
        .call(
            "update_layer",
            json!({"id": "L00", "material": 0, "kerf_mm": 0.1}),
        )
        .unwrap();
    assert_eq!(layer["layer"]["kerf_mm"], 0.1);
    assert_eq!(layer["layer"]["mode"], "line");
    assert_eq!(layer["layer"]["air_assist"], true);
    let stats = c.call("preview_job_stats", json!({})).unwrap();
    assert!(stats["stats"]["cut_distance_mm"].as_f64().unwrap() > 150.0);
    assert_eq!(stats["warnings"], json!([]));
    let gcode = c.call("export_gcode", json!({"max_lines": 5})).unwrap();
    assert_eq!(gcode["complete"], false);
    assert!(gcode["gcode"].as_str().unwrap().contains("G21"));
    let list = c
        .call("list_machine_profiles", json!({"brand": "sculpfun"}))
        .unwrap();
    assert_eq!(list["profiles"].as_array().unwrap().len(), 18);
}

#[test]
fn bad_arguments_are_explained_and_change_nothing() {
    let c = Client::new(EDIT);
    for (tool, args) in [
        ("add_shape", json!({"type": "rect", "width": 5})),
        (
            "add_shape",
            json!({"type": "rect", "width": -5, "height": 1}),
        ),
        ("add_shape", json!({"type": "path", "d": "M0 0 L nope"})),
        (
            "add_shape",
            json!({"type": "rect", "width": 5, "height": 5, "layer": "L99"}),
        ),
        (
            "add_shape",
            json!({"type": "rect", "width": 5, "height": 5, "typo": 1}),
        ),
        ("transform_shapes", json!({"ids": [42], "dx": 1})),
        ("transform_shapes", json!({"ids": []})),
        ("update_layer", json!({"id": "L00", "max_power_pct": 500})),
        ("update_layer", json!({"id": "L00", "speed": 5})),
        ("apply_machine_profile", json!({"id": "nope"})),
        ("export_gcode", json!({})),
        ("save_project", json!({})),
        ("undo", json!({"steps": 3})),
    ] {
        let problem = c.call(tool, args.clone()).unwrap_err();
        assert!(!problem.is_empty(), "{tool} {args}");
    }
    let w = c.workspace.lock();
    assert!(!w.is_modified() && !w.registry.can_undo());
}

#[test]
fn permissions_block_edits_and_the_laser() {
    let c = Client::new(Permissions::default());
    let tools = c.tools();
    for name in [
        "get_project_info",
        "list_layers",
        "list_shapes",
        "measure_bounds",
        "preview_job_stats",
        "list_machine_profiles",
    ] {
        assert!(tools.iter().any(|t| t == name), "{name}");
    }
    assert!(
        !tools
            .iter()
            .any(|t| t == "add_shape" || t == "laser_start_job")
    );
    let rect = json!({"type": "rect", "width": 5, "height": 5});
    assert!(
        c.call("add_shape", rect.clone())
            .unwrap_err()
            .contains("blocked")
    );
    assert!(c.workspace.lock().project.shapes().is_empty());

    c.server.set_permissions(EDIT);
    for name in [
        "add_shape",
        "transform_shapes",
        "set_shape_layer",
        "update_layer",
        "boolean_op",
        "offset_shapes",
        "undo",
        "redo",
        "export_gcode",
        "apply_machine_profile",
    ] {
        assert!(c.tools().iter().any(|t| t == name), "{name}");
    }
    c.call("add_shape", rect).unwrap();
    for tool in ["laser_start_job", "laser_jog"] {
        assert!(c.call(tool, json!({})).unwrap_err().contains("blocked"));
    }
    let journal = c.server.journal();
    assert!(!journal.back().unwrap().ok);
    assert_eq!(journal.back().unwrap().tool.as_deref(), Some("laser_jog"));
}

#[test]
fn an_allowed_agent_can_drive_the_simulator() {
    let c = Client::new(Permissions {
        edit: true,
        laser: true,
    });
    assert!(
        c.call("laser_jog", json!({"dx": 1})).is_err(),
        "not connected"
    );
    {
        let mut w = c.workspace.lock();
        let simulator = Simulator::new(300.0, 200.0, 6000.0).with_speed(100.0);
        w.controller.connect_simulator(simulator);
        assert!(w.controller.wait_until(Duration::from_secs(5), |c| {
            *c.state() == ControllerState::Idle
        }));
    }
    c.call(
        "add_shape",
        json!({"type": "rect", "x": 50, "y": 50, "width": 20, "height": 20}),
    )
    .unwrap();
    c.call("laser_start_job", json!({})).unwrap();
    let mut w = c.workspace.lock();
    assert!(
        w.controller
            .wait_until(Duration::from_secs(10), |c| c.finished_jobs() == 1)
    );
}

#[test]
fn stdio_answers_line_by_line() {
    let c = Client::new(EDIT);
    let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n";
    let mut output = Vec::new();
    serve_stdio(&c.server, input.as_bytes(), &mut output).unwrap();
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!((&lines[0]["id"], &lines[1]["id"]), (&json!(1), &json!(2)));
}

fn http(server: &HttpServer, head: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(server.address()).unwrap();
    write!(
        stream,
        "{head}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let status = text.split(' ').nth(1).unwrap().parse().unwrap();
    let body = text.split_once("\r\n\r\n").unwrap().1.to_owned();
    (status, body)
}

const PING: &str = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

#[test]
fn http_checks_host_origin_and_token() {
    let c = Client::new(EDIT);
    let server = HttpServer::start(c.server.clone(), 0, Some("secret".into())).unwrap();
    let port = server.port();
    let host = format!("Host: 127.0.0.1:{port}");
    let auth = "Authorization: Bearer secret";
    let ok = format!("POST /mcp HTTP/1.1\r\n{host}\r\n{auth}");
    let (status, body) = http(&server, &ok, PING);
    assert_eq!((status, body.contains("\"result\":{}")), (200, true));
    for (expected, head) in [
        (401, format!("POST /mcp HTTP/1.1\r\n{host}")),
        (
            401,
            format!("POST /mcp HTTP/1.1\r\n{host}\r\nAuthorization: Bearer secreT"),
        ),
        (
            403,
            format!("POST /mcp HTTP/1.1\r\nHost: evil.example\r\n{auth}"),
        ),
        (403, format!("{ok}\r\nOrigin: https://evil.example")),
        (
            403,
            format!("{ok}\r\nOrigin: http://localhost.evil.example"),
        ),
        (200, format!("{ok}\r\nOrigin: http://localhost:3000")),
        (405, format!("GET /mcp HTTP/1.1\r\n{host}\r\n{auth}")),
        (404, format!("GET /other HTTP/1.1\r\n{host}\r\n{auth}")),
    ] {
        assert_eq!(http(&server, &head, PING).0, expected, "{head}");
    }
    let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert_eq!(http(&server, &ok, note), (202, String::new()));
    assert_eq!(http(&server, &ok, "{").0, 400);
}

#[test]
fn http_checks_the_headers_of_the_current_revision() {
    let c = Client::new(EDIT);
    let server = HttpServer::start(c.server.clone(), 0, None).unwrap();
    let base = format!("POST /mcp HTTP/1.1\r\nHost: localhost:{}", server.port());
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"undo","_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#;
    let good = format!(
        "{base}\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: undo"
    );
    assert_eq!(http(&server, &good, body).0, 200);
    let (status, answer) = http(&server, &good.replace("Name: undo", "Name: redo"), body);
    assert_eq!((status, answer.contains("-32020")), (400, true));
    assert_eq!(http(&server, &base, body).0, 400);
}

#[test]
fn event_streams_serve_older_clients() {
    let c = Client::new(EDIT);
    let server = HttpServer::start(c.server.clone(), 0, None).unwrap();
    let host = format!("Host: 127.0.0.1:{}", server.port());
    let mut stream = TcpStream::connect(server.address()).unwrap();
    write!(stream, "GET /sse HTTP/1.1\r\n{host}\r\n\r\n").unwrap();
    let mut lines = BufReader::new(stream).lines().map(Result::unwrap);
    let endpoint = lines.find_map(|l| l.strip_prefix("data: ").map(str::to_owned));
    let head = format!("POST {} HTTP/1.1\r\n{host}", endpoint.unwrap());
    assert_eq!(http(&server, &head, PING).0, 202);
    let answer = lines.find_map(|l| l.strip_prefix("data: ").map(str::to_owned));
    assert!(answer.unwrap().contains("\"id\":1"));
    let wrong = format!("POST /messages?session=nope HTTP/1.1\r\n{host}");
    assert_eq!(http(&server, &wrong, PING).0, 404);
}

#[test]
fn the_port_is_free_again_after_a_stop() {
    let c = Client::new(EDIT);
    let server = HttpServer::start(c.server.clone(), 0, None).unwrap();
    let port = server.port();
    assert!(HttpServer::start(c.server.clone(), port, None).is_err());
    drop(server);
    assert!(HttpServer::start(c.server.clone(), port, None).is_ok());
    assert_ne!(new_token(), new_token());
    assert_eq!(new_token().len(), 32);
}

#[test]
fn boxes_nesting_and_tracing() {
    let c = Client::new(EDIT);
    let size = json!({"width_mm": 60, "depth_mm": 50, "height_mm": 40, "thickness_mm": 3});
    let made = c.call("add_box", size).unwrap();
    assert_eq!(made["created"].as_array().unwrap().len(), 6);
    let packed = c.call("nest_shapes", json!({"spacing_mm": 1})).unwrap();
    assert_eq!(packed, json!({"parts": 6, "outside_the_bed": 0}));
    assert_eq!(c.call("undo", json!({})).unwrap()["changed"], true);

    // A dark square of 20 mm in a light picture of 40 mm.
    let pixels = (0..40 * 40)
        .map(|i| {
            let inside = |v: i32| (10..30).contains(&v);
            if inside(i % 40) && inside(i / 40) {
                20
            } else {
                230
            }
        })
        .collect();
    let image = cb_core::ImageData::new(40, 40, 1.0, pixels).unwrap();
    let command = cb_core::Command::add_image(cb_core::LayerId::Cut(2), image, 100.0, 80.0);
    let id = c.workspace.lock().execute(command).unwrap().created[0];
    let args = json!({"id": id, "layer": "L03", "delete_image": true});
    let traced = c.call("trace_image", args).unwrap()["created"][0].clone();
    let bounds = c.call("measure_bounds", json!({"ids": [traced]})).unwrap();
    let near = |key: &str, v: f64| (bounds["bounds"][key].as_f64().unwrap() - v).abs() < 0.2;
    assert!(near("width", 20.0) && near("x_min", 90.0) && near("y_min", 70.0));
    assert!(c.call("trace_image", json!({"id": traced})).is_err());
    assert!(c.call("measure_bounds", json!({"ids": [id]})).is_err());
}
