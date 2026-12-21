# CutBeam

CutBeam is a desktop program for laser engraving and laser cutting, written in Rust. It is under construction. Today the repository holds the core library only: there is no window to open and nothing talks to a machine yet.

## What works

`cb-core` has the project model, with 24 cut layers, two guide layers and pages. It handles rectangles, ellipses, polygons, paths, text, pictures and QR codes, and it can weld, subtract, intersect, offset and repeat shapes.

Every edit is a command that can be saved as JSON and undone. Undo restores the previous state exactly.

## What comes next

1. `cb-io`: `.cutbeam` files, SVG, DXF and pictures
2. `cb-cam`: toolpaths and G-code
3. `cb-controller`: machine profiles, serial link and a simulator
4. `cb-mcp`: a local server for AI agents, with laser control off by default
5. `cb-ui`: the desktop application

## Build

You need Rust 1.92 or later.

```
cargo test --workspace
```

Lengths are in millimetres, and Y points up.

## License

MIT or Apache-2.0, as you prefer. See [LICENSE](LICENSE).
