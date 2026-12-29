# CutBeam

CutBeam is a desktop program for laser engraving and laser cutting. You draw or import a design, give each colour its speed and power, check the result in a preview, then send it to the machine. The interface is in French and English.

It is written in Rust and free to use, change and share.

This is an early version. The test suite runs whole jobs on a simulated controller, but no real machine has been tried yet. If you connect one, start with **Frame** (laser off), then a scrap piece at low power.

## Before you burn anything

A laser can blind you and start a fire. Wear goggles made for the wavelength of your laser, keep the room ventilated and an extinguisher within reach, and stay next to the machine until it stops. Never laser PVC or vinyl: they give off chlorine.

## How it works

The window is the drawing. Tools are at the left, and small tabs at the right hold the rest:

- **Layers**: speed, power and mode of each colour. Choose your material once, then click a layer: CutBeam offers to engrave or to cut, with the values of your machine.
- **Laser**: connection, Start, Pause and Stop, time of the job.
- **Head**: arrows to move the head, and the place where the job starts.
- **Presets** and **Console**.

**Job settings** opens every setting in one window, with a short explanation and a drawing for each. Search for one by name, or choose how many you want to see: Simple, Advanced or All.

### Where the head is

A machine does not know where its head is when it is switched on. With limit switches, press **Home**. Without them, CutBeam asks you to bring the head to a corner of the bed with the arrows. Until then, it refuses to burn a drawing at its place, because the head could hit the frame. It also refuses a job that would leave the bed.

## What it does

- Draws lines, rectangles, ellipses, polygons, stars, text and QR codes, with node editing, tabs, offsets, welding, subtraction and arrays. Scissors remove the part of a line between two crossings.
- Opens SVG, DXF, PDF, PNG, JPG, BMP, WebP and HEIC files. Exports SVG, DXF and G-code.
- Has 24 cut layers and two guide layers that never reach the laser.
- Looks at a photo and offers settings that keep its light, its shadows and its details, shown burnt on the material you chose.
- Takes the background off a photo, corrects the edge where you paint, and draws the outline to cut around it.
- Draws a photo with dots, or with lines, waves, a spiral or hatching.
- Reads the photo of a material test, finds the best square and keeps its speed and power.
- Has ready-made models: sign, key ring, coaster, gift tag, medal, bookmark, house number, pet tag. Type the text, get the drawing.
- Makes a series from a table and a folder: each piece gets its own texts and its own photo or logo.
- Turns a picture into outlines to cut or fill.
- Makes finger-jointed boxes from their sizes and the thickness of the sheet.
- Makes slits that let wood bend, from the thickness and the angle, and warns when the bend is too tight.
- Cuts a drawing larger than the bed into several pages, for one sheet that you move or for plates that lock together.
- Makes a cardboard template that holds ready-made pieces, with the engraving at each place.
- Cuts a photo or a drawing into a jigsaw puzzle.
- Turns a text into a stencil, with bridges that hold the middle of the letters.
- Packs parts on the bed to save material, with small parts inside the holes of others.
- Follows outlines, fills areas in sweeps or rings, and engraves photos with five kinds of dithering. Kerf compensation keeps parts at their drawn size.
- Has settings for clean cuts: lead-in, overcut, pierce time, dashes, a lower head at each pass, and your own G-code before and after the job.
- Plays the job in a preview, with the estimated time, as a drawing or as burnt wood.
- Keeps a history of the jobs, to make one again, and reminds you to clean the lens.
- Remembers your leftover sheets and packs a drawing in the one that fits best.
- Talks to GRBL, grblHAL, FluidNC and Marlin controllers over USB serial, and includes a simulator so you can try everything without a machine.
- Engraves round objects with a rotary attachment, chuck or rollers, plugged in place of the Y motor.
- Resumes a job after a power cut, a pulled cable or a stop.
- Burns a place again: paint where the cut did not go through, and only that part is done.
- Checks the job before it starts (lines drawn twice, open outlines, cuts too weak for the sheet, thin parts) and fixes most problems in one click.
- Works out a selling price from the sheet, the laser time, your work and your margin.
- Prints serial numbers, dates and CSV columns in texts.

Projects are saved as `.cutbeam` files, which are plain JSON.

## Machines

The list holds 53 profiles for Sculpfun, xTool, Atomstack, Ortur, Creality, TwoTrees, Longer and Elegoo machines, plus generic diode and CO2 ones. Each profile says where its numbers come from: the maker, a review, or an estimate that you should check. The material settings are starting points. Run a material test on your own machine before trusting them.

The xTool S1 and F1 and the Sculpfun G9 use their maker's own connection. Their profiles help you prepare a job, but CutBeam may not be able to drive them.

Machine brands belong to their owners. CutBeam is not affiliated with any maker.

## Install on Windows

There are two downloads:

- `CutBeam-x.y.z-setup.exe` installs the program for you only, without administrator rights. It adds a Start menu entry and can open `.cutbeam` files. Remove it from the Windows settings, like any other program. Your projects are never deleted.
- `CutBeam-x.y.z-portable.zip` needs no installation. Unzip it anywhere, a USB stick for example. Settings stay in the `data` folder next to the program.

The files are not signed, so Windows may show a warning the first time. Compare the download with `SHA256SUMS.txt` before you choose to run it anyway.

## Updates

CutBeam looks for a new version on this page when it starts. When there is one, a blue **Update to x.y.z** button appears at the top right. Click it: CutBeam downloads the new version, checks it, closes, and opens again with your project. It asks before it closes if you have unsaved changes, and it waits for the end of a running job.

You can turn the check off in **Settings > General and look**. It sends nothing about you or your projects.

## Build

You need Rust 1.92 or later. On Linux, also install the development packages for `libudev`, `openssl` and GTK 3.

```
cargo run --release -p cb-ui
```

## AI agents

CutBeam has a server for the Model Context Protocol, so an AI agent can read the open project, draw, change layers and export G-code. It is off by default. Turn it on in **Settings > MCP server**, then copy the configuration from the same page.

The server listens on `127.0.0.1` only and asks for a token. Editing is a separate permission. Moving the head or firing the laser is another one, and it stays blocked until you allow it. Whatever an agent draws can be undone.

An agent can also start CutBeam without a window:

```
cutbeam --mcp --allow-edit my-project.cutbeam
```

## Code

| Crate | Role |
|---|---|
| `cb-core` | project, layers, shapes and undoable commands |
| `cb-io` | `.cutbeam`, SVG, DXF, pictures and dithering |
| `cb-cam` | toolpaths, time estimate and G-code |
| `cb-controller` | machine profiles, serial link and simulator |
| `cb-mcp` | server for AI agents |
| `cb-ui` | the application |
| `cb-brand` | colours and logo |
| `cb-deploy` | Windows installer and packaging |

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to test a change and add a machine.

## License

MIT or Apache-2.0, as you prefer. See [LICENSE](LICENSE). The serial port library, `serialport`, is under MPL-2.0. HEIC photos use the HEVC standard, which is covered by patents in some countries: these licences say nothing about them.
