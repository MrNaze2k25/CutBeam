# Contributing

## Checks

Run these before you send a change:

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
```

The interface tests drive the real application without opening a window. To look at the screens, ask for pictures:

```
CUTBEAM_SHOTS=some/folder cargo test -p cb-ui --test window -- --test-threads=1
```

## Rules of the code

- Lengths are millimetres, speeds are millimetres per minute, and Y points up. Only `cb-cam` knows the corner where a machine puts its zero.
- Every change to a project is a `Command`. The interface and the MCP server use the same ones.
- Library code never calls `unwrap` or `expect`. Files, serial data and numbers typed by the user can always be wrong.
- The laser is off at the start and at the end of a program, and during rapid moves. A test reads the G-code back to check it.

## Adding a machine

Edit `assets/profiles/machines_presets.json`. Set `confidence` to `vendor` when the maker publishes the numbers, `reported` when they come from a review or an owner, and `estimated` otherwise. In your pull request, link the page where you found them. If you own the machine, the answer to `$$` is the best source.

## Making a release

On Windows, run `publier.bat`. It asks for the version number, runs the tests, builds the downloads, and asks again before it sends anything to GitHub. Every installed CutBeam then offers the update. `publier.bat essai` does the same without sending. The first run can install GitHub's command line tool and create the public project.

The update button only exists in programs built this way, because the script tells them the address of the project.

This command only writes the installer, the portable archive and their checksums in `dist`:

```
cargo run -p cb-deploy --bin package
```

After a change of the logo, first run `cargo run -p cb-brand --example make_icon`.

## Origin of the code

Send only code, icons and texts that you wrote or that have a compatible license. Do not use anything taken from closed software: no decompiled code, no private file formats, no copied icons.
